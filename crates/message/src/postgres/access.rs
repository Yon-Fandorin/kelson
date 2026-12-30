//! Application operations share the time spent registering subscriptions.

use sqlx::PgConnection;
use tokio::time::Instant;

use super::{
    attached::Attached,
    command, dead, query,
    request::{self, Operation},
    submit, subscription,
    transaction::bounded,
    write::{Policy, write},
};
pub use super::{registration::register, retention::prune};
use crate::{
    CancelDecision, CommandId, Job, JobQuery, MessageKind, Replay, Result, Status, Subscription,
    SubscriptionInfo,
    journal::{Call, record_submission},
    store::{Accepted, LOCK_WAIT, Store, Submit},
};

pub struct Access<'a> {
    journal: &'a Attached,
    started: Instant,
}

impl<'a> Access<'a> {
    pub fn new(journal: &'a Attached, started: Instant) -> Self {
        Self { journal, started }
    }

    pub async fn submit(
        self,
        call: Option<Call>,
        request: Submit,
        committed: impl FnOnce() -> Result<()> + Send + 'static,
    ) -> Result<Accepted> {
        request::send(
            self.journal,
            Policy::submit(self.started, &request),
            call,
            request,
            |db, request| Box::pin(submit::submit(db, request)),
            move |input, accepted| {
                let receipt = record_submission(input, accepted);
                committed()?;

                Ok(receipt)
            },
        )
        .await
    }

    pub async fn status(self, id: CommandId) -> Result<Option<Status>> {
        self.read(async move |db| command::status(db, id).await)
            .await
    }

    pub async fn jobs(self, query: JobQuery) -> Result<Vec<Job>> {
        self.read(async move |db| query::jobs(db, &query).await)
            .await
    }

    pub async fn subscriptions(self) -> Result<Vec<(SubscriptionInfo, MessageKind)>> {
        self.read(subscription::subscriptions).await
    }

    async fn read<T>(self, operation: impl AsyncFn(&mut PgConnection) -> Result<T>) -> Result<T> {
        bounded(self.started + LOCK_WAIT, self.journal.flush()).await?;

        write(
            || &self.journal.store.pool,
            Policy::Admission(self.started, None),
            &operation,
            async |db, read| read(db).await,
        )
        .await
    }

    pub async fn cancel(
        self,
        id: CommandId,
        notify: impl FnOnce(Option<CancelDecision>) + Send + 'static,
    ) -> Result<Option<CancelDecision>> {
        request::send(
            self.journal,
            Policy::Admission(self.started, None),
            None,
            id,
            |db, id| Box::pin(command::cancel(db, *id)),
            move |_, decision| {
                notify(decision);

                Ok(decision)
            },
        )
        .await
    }

    pub async fn release_dead(self, group: &str, id: CommandId) -> Result<()> {
        self.update(
            Policy::Admission(self.started, None),
            (group.to_owned(), id),
            |db, (group, id)| Box::pin(dead::release_dead(db, group, *id)),
        )
        .await
    }

    pub async fn retry_dead(self, group: &str, id: CommandId) -> Result<()> {
        self.update(
            Policy::Admission(self.started, None),
            (group.to_owned(), id),
            |db, (group, id)| Box::pin(dead::retry_dead(db, group, *id)),
        )
        .await
    }

    pub async fn replay(self, subscription: &Subscription, replay: Replay) -> Result<usize> {
        self.update(
            Policy::Admin(self.started),
            (subscription.clone(), replay),
            |db, (sub, replay)| Box::pin(subscription::replay(db, sub, replay)),
        )
        .await
    }

    pub async fn remove(
        self,
        subscription: &Subscription,
        active: Option<MessageKind>,
    ) -> Result<usize> {
        self.update(
            Policy::Admin(self.started),
            (subscription.clone(), active),
            |db, (sub, active)| Box::pin(subscription::remove(db, sub, *active)),
        )
        .await
    }

    async fn update<I: Send + Sync + 'static, T: Send + 'static>(
        &self,
        policy: Policy,
        input: I,
        operation: Operation<I, T>,
    ) -> Result<T> {
        request::send(self.journal, policy, None, input, operation, |_, value| {
            Ok(value)
        })
        .await
    }
}
