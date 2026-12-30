//! Holds a unit of work in the drain until its permit is dropped.

use std::fmt;

use tokio::task::JoinHandle;
use tokio_util::{sync::CancellationToken, task::task_tracker::TaskTrackerToken};

/// One unit of admitted work that counts toward the drain until dropped.
#[must_use = "hold the permit until the work finishes"]
pub struct Permit {
    _work: TaskTrackerToken,
    cancel: CancellationToken,
}

pub fn issue(work: TaskTrackerToken, cancel: CancellationToken) -> Permit {
    Permit {
        _work: work,
        cancel,
    }
}

impl Permit {
    /// Spawns a Tokio task that holds this permit until it finishes, panics or is aborted.
    ///
    /// Dropping the [`JoinHandle`] leaves the task running. The drain still waits for it.
    ///
    /// ```
    /// # use kelson_lifecycle::Lifecycle;
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let mut service = Lifecycle::new();
    /// # service.mark_ready();
    /// # let handle = service.handle();
    /// let permit = handle.try_admit().ok_or("service unavailable")?;
    /// let task = permit.spawn(async { 42 });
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
            // Capture work first so an unpolled task drops it before releasing the permit.
            let output = future.await;
            drop(self);

            output
        })
    }

    /// Waits for the controller to request cancellation.
    ///
    /// [`Lifecycle::shutdown`](crate::Lifecycle::shutdown) requests cancellation on timeout, clock
    /// error or interruption. With [`Lifecycle::quiesce`](crate::Lifecycle::quiesce), dropping the
    /// [`Drain`](crate::Drain) requests cancellation. Dropping the
    /// [`Lifecycle`](crate::Lifecycle) itself also requests cancellation. Finish cleanup and drop
    /// the permit promptly.
    ///
    /// Use [`Handle::closed`](crate::Handle::closed) to start normal cleanup. A worker that holds
    /// its permit while waiting only for cancellation blocks [`Drain::wait`](crate::Drain::wait)
    /// indefinitely.
    pub async fn cancelled(&self) {
        self.cancel.cancelled().await;
    }
}

impl fmt::Debug for Permit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Permit")
            .field("cancelled", &self.cancel.is_cancelled())
            .finish_non_exhaustive()
    }
}
