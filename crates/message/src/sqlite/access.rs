//! Requests that a dispatcher sends to the journal writer.

use std::{borrow::Borrow, sync::mpsc::Sender};

use tokio::time;

use super::{
    journal::{Clock, Journal},
    request::{Policy, Request},
};
use crate::{
    CancelDecision, CommandId, Job, JobQuery, MessageKind, Replay, Result, Status, Subscription,
    SubscriptionInfo,
    journal::{Call, bytes, record_submission},
    store::{Accepted, Registration, Submit},
};

pub struct Access<'a> {
    pub tx: &'a Sender<Request>,
    pub started: time::Instant,
}

impl<'a> Access<'a> {
    pub fn new(tx: &'a Sender<Request>, started: time::Instant) -> Self {
        Self { tx, started }
    }

    pub async fn attach(self, clock: Clock, routes: Vec<Registration>) -> Result<()> {
        self.call(
            (clock, routes),
            |journal, (clock, routes): &(Clock, Vec<Registration>)| {
                journal.clock.replace(clock.clone());

                journal.register(routes)
            },
        )
        .await
    }

    pub async fn submit(
        self,
        call: Option<Call>,
        request: Submit,
        committed: impl FnOnce() -> Result<()> + Send + 'static,
    ) -> Result<Accepted> {
        let messages = match &request {
            Submit::FollowUp(messages) => {
                let bytes = bytes(messages);

                return Request::send(
                    self.tx.clone(),
                    request,
                    Journal::submit,
                    bytes,
                    Policy::Wait,
                    record_submission,
                )
                .await?;
            },
            Submit::New { messages, .. } => messages,
        };

        let bytes = bytes(messages);

        self.send(
            call,
            request,
            Journal::submit,
            bytes,
            move |input, accepted| {
                let receipt = record_submission(input, accepted);
                committed()?;

                Ok(receipt)
            },
        )
        .await?
    }

    pub async fn status(self, id: CommandId) -> Result<Option<Status>> {
        self.call(id, Journal::status).await
    }

    pub async fn cancel(
        self,
        id: CommandId,
        notify: impl FnOnce(Option<CancelDecision>) + Send + 'static,
    ) -> Result<Option<CancelDecision>> {
        self.send(None, id, Journal::cancel, 0, move |_, decision| {
            notify(decision);

            decision
        })
        .await
    }

    pub async fn release_dead(self, group: &str, id: CommandId) -> Result<()> {
        self.call((group.to_owned(), id), Journal::release_dead)
            .await
    }

    pub async fn jobs(self, query: JobQuery) -> Result<Vec<Job>> {
        self.call(query, Journal::jobs).await
    }

    pub async fn subscriptions(self) -> Result<Vec<(SubscriptionInfo, MessageKind)>> {
        self.call((), Journal::subscriptions).await
    }

    pub async fn retry_dead(self, group: &str, id: CommandId) -> Result<()> {
        self.call((group.to_owned(), id), Journal::retry_dead).await
    }

    pub async fn replay(self, subscription: &Subscription, replay: Replay) -> Result<usize> {
        self.call((subscription.clone(), replay), Journal::replay)
            .await
    }

    pub async fn remove(
        self,
        subscription: &Subscription,
        active: Option<MessageKind>,
    ) -> Result<usize> {
        self.call((subscription.clone(), active), Journal::remove)
            .await
    }

    async fn call<A: ?Sized + 'static, O: Send + 'static>(
        self,
        input: impl Borrow<A> + Send + 'static,
        operation: fn(&Journal, &A) -> Result<O>,
    ) -> Result<O> {
        self.send(None, input, operation, 0, |_, value| value).await
    }
}
