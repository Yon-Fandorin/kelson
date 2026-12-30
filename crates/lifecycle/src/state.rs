//! Service stages, work registration and cancellation.

use std::fmt;

use tokio::sync::watch;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{AdmitError, Permit, permit::issue};

/// Service state visible to readiness probes and workers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Phase {
    /// Startup is in progress. Admission is closed.
    Starting,

    /// The service is ready to accept work.
    Ready,

    /// Readiness is off. Admission stays open only during the delay in
    /// [`Lifecycle::shutdown`](crate::Lifecycle::shutdown).
    /// Use [`Handle::try_admit`](crate::Handle::try_admit) to request work.
    Draining,

    /// The controller has stopped. Workers may still be handling cancellation.
    Stopped,
}

#[derive(Clone, Copy)]
enum Stage {
    Starting,
    Ready,
    Delaying,
    Closed,
    Stopped,
}

// The controller, handles and concurrency limits share this state.
#[derive(Clone)]
pub struct State {
    stage: watch::Sender<Stage>,
    work: TaskTracker,
    cancel: CancellationToken,
}

impl State {
    pub fn new() -> Self {
        Self {
            stage: watch::Sender::new(Stage::Starting),
            work: TaskTracker::new(),
            cancel: CancellationToken::new(),
        }
    }

    pub fn phase(&self) -> Phase {
        match *self.stage.borrow() {
            Stage::Starting => Phase::Starting,
            Stage::Ready => Phase::Ready,
            Stage::Delaying | Stage::Closed => Phase::Draining,
            Stage::Stopped => Phase::Stopped,
        }
    }

    pub async fn started(&self) {
        self.wait_for(|stage| !matches!(stage, Stage::Starting))
            .await;
    }

    pub async fn draining(&self) {
        self.wait_for(|stage| matches!(stage, Stage::Delaying | Stage::Closed | Stage::Stopped))
            .await;
    }

    pub async fn closed(&self) {
        self.wait_for(|stage| matches!(stage, Stage::Closed | Stage::Stopped))
            .await;
    }

    async fn wait_for(&self, reached: impl FnMut(&Stage) -> bool) {
        // `self` holds a sender, so the channel cannot close and end the wait early.
        let _ = self.stage.subscribe().wait_for(reached).await;
    }

    pub async fn stopped(&self) {
        self.cancel.cancelled().await;
    }

    pub fn mark_ready(&self) {
        self.stage.send_replace(Stage::Ready);
    }

    pub fn begin_delay(&self) {
        self.stage.send_replace(Stage::Delaying);
    }

    pub fn close(&self) {
        self.stage.send_replace(Stage::Closed);
        self.work.close();
    }

    pub fn stop(&self) {
        self.stage.send_replace(Stage::Stopped);
        self.cancel.cancel();
    }

    pub fn in_flight(&self) -> usize {
        self.work.len()
    }

    pub async fn wait(&self) {
        self.work.wait().await;
    }

    pub fn admit<T>(
        &self,
        reserve: impl FnOnce() -> Result<T, AdmitError>,
    ) -> Result<(Permit, T), AdmitError> {
        // Keep the stage read guard until the work is registered.
        let stage = self.stage.borrow();
        if !matches!(*stage, Stage::Ready | Stage::Delaying) {
            return Err(AdmitError::Inactive);
        }

        let reserved = reserve()?;
        let permit = issue(self.work.token(), self.cancel.clone());
        drop(stage);

        Ok((permit, reserved))
    }
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let phase = self.phase();

        f.debug_struct("State")
            .field("phase", &phase)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
