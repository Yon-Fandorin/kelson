use tokio::{sync::OwnedSemaphorePermit, task::JoinHandle};

use crate::Permit;

/// A permit that holds one slot under a [`ConcurrencyLimit`](crate::ConcurrencyLimit) and counts
/// toward the service's drain.
///
/// Use [`Self::spawn`] to keep the slot even if the caller stops waiting for a reply.
/// Dropping the permit releases the slot first, then removes the work from the drain count.
#[derive(Debug)]
#[must_use = "hold the permit until the work finishes"]
pub struct LimitedPermit {
    // Fields drop in declaration order. Return capacity before waking the drain.
    _slot: OwnedSemaphorePermit,
    permit: Permit,
}

pub fn issue(slot: OwnedSemaphorePermit, permit: Permit) -> LimitedPermit {
    LimitedPermit {
        _slot: slot,
        permit,
    }
}

impl LimitedPermit {
    /// Spawns a Tokio task that holds this slot and permit until it finishes, panics or is aborted.
    ///
    /// Dropping the [`JoinHandle`] leaves the task running with its slot and permit.
    ///
    /// ```
    /// # use kelson_lifecycle::ConcurrencyLimit;
    /// # async fn export(limit: &ConcurrencyLimit) -> Result<(), Box<dyn std::error::Error>> {
    /// let task = limit.admit().await?.spawn(async { 42 });
    /// assert_eq!(task.await?, 42);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if called outside a Tokio runtime.
    #[track_caller]
    pub fn spawn<F>(self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        tokio::spawn(async move {
            // Capture work first so an unpolled task drops it before releasing the slot.
            let output = future.await;
            drop(self);

            output
        })
    }

    /// Waits for the same cancellation request as [`Permit::cancelled`].
    ///
    /// Start normal cleanup on [`Handle::closed`](crate::Handle::closed). Waiting only for
    /// cancellation while holding this permit can block [`Drain::wait`](crate::Drain::wait)
    /// indefinitely.
    pub async fn cancelled(&self) {
        self.permit.cancelled().await;
    }
}
