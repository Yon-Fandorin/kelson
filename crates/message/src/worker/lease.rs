//! The application shares admission and cancellation between all worker handles.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use tokio::{sync::Mutex as AsyncMutex, time};
use tokio_util::sync::CancellationToken;

use crate::{
    CancelDecision, CommandId, Error, Kind, Result,
    store::{Claim, LOCK_WAIT, Lease, Store},
};

#[derive(Default)]
pub struct Driver {
    pub active: AsyncMutex<()>,
    pub memory: Arc<Signals>,
    pub journal: Arc<Signals>,
}

#[derive(Default)]
pub struct Signals {
    pub admission: Arc<AsyncMutex<()>>,
    commands: Mutex<HashMap<CommandId, (u64, CancellationToken)>>,
}

impl Signals {
    fn commands(&self) -> MutexGuard<'_, HashMap<CommandId, (u64, CancellationToken)>> {
        self.commands.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub async fn cancel(
        &self,
        id: CommandId,
        started: time::Instant,
        operation: impl Future<Output = Result<Option<CancelDecision>>>,
    ) -> Result<Option<CancelDecision>> {
        let notify = self.cancellation(id, started).await?;
        let decision = operation.await?;
        notify(decision);

        Ok(decision)
    }

    // Hold off new claims until the writer confirms cancellation, even if the caller leaves.
    pub async fn cancellation(
        &self,
        id: CommandId,
        started: time::Instant,
    ) -> Result<impl FnOnce(Option<CancelDecision>) + use<>> {
        let guard = time::timeout_at(started + LOCK_WAIT, self.admission.clone().lock_owned())
            .await
            .map_err(|_| {
                Error::from_kind(Kind::Unavailable).context("timed out waiting for a claim")
            })?;

        let signal = self.commands().get(&id).cloned();

        Ok(move |decision| {
            drop(guard);
            if matches!(
                decision,
                Some(CancelDecision::Requested | CancelDecision::AlreadyRequested)
            ) && let Some((_, token)) = signal
            {
                token.cancel();
            }
        })
    }
}

// A task holds its lease until the handler exits, then hands it to the result batch.
pub struct Held<S: Store> {
    store: Arc<S>,
    signals: Arc<Signals>,
    pub lease: Lease,
    pub route: usize,
    command: Option<CommandId>,
    pub cancel: CancellationToken,
    pub committed: bool,
}

impl<S: Store> Drop for Held<S> {
    fn drop(&mut self) {
        if let Some(id) = self.command {
            let mut commands = self.signals.commands();
            if commands
                .get(&id)
                .is_some_and(|(run, _)| *run == self.lease.run)
            {
                commands.remove(&id);
            }
        }

        if !self.committed {
            self.store.release(self.lease.clone());
        }
    }
}

impl<S: Store> Held<S> {
    pub fn new(store: Arc<S>, signals: Arc<Signals>, claim: &Claim) -> Self {
        let cancel = claim
            .signals
            .as_ref()
            .map(|s| s.cancel.clone())
            .unwrap_or_default();
        let command = claim
            .message
            .target
            .is_some()
            .then_some(claim.message.meta.id);
        if let Some(id) = command {
            signals
                .commands()
                .insert(id, (claim.lease.run, cancel.clone()));
        }

        Self {
            store,
            signals,
            lease: claim.lease.clone(),
            route: claim.route,
            command,
            cancel,
            committed: false,
        }
    }
}
