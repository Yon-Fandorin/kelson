//! The service controller and the drain that owns it after admission closes.

use kelson_time::{Clock, TimeOverflow};

use crate::{
    Handle, Phase, Shutdown, budget::wait_for_budget, handle::create_handle, state::State,
};

/// Result of waiting for admitted work during shutdown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[must_use = "check whether shutdown timed out with work still running"]
#[non_exhaustive]
pub enum DrainOutcome {
    /// Every permit was released.
    Drained,

    /// The deadline expired and the controller requested cancellation.
    TimedOut {
        /// Number of permits still held just before the controller requested
        /// cancellation. This count is at least one. A counted worker may
        /// finish before it receives the request.
        in_flight: usize,
    },
}

/// Controller that solely owns a service's phase transitions.
///
/// Dropping the controller closes admission and requests cancellation.
#[derive(Debug)]
pub struct Lifecycle {
    state: State,
}

impl Lifecycle {
    /// Starts a service in [`Phase::Starting`].
    pub fn new() -> Self {
        Self {
            state: State::new(),
        }
    }

    /// Returns a handle that can observe the service and admit work.
    pub fn handle(&self) -> Handle {
        create_handle(self.state.clone())
    }

    /// Opens admission. Repeated calls leave the service ready.
    pub fn mark_ready(&mut self) {
        self.state.mark_ready();
    }

    /// Turns off readiness and permanently closes admission before returning.
    ///
    /// Quiescing works even during startup. It wakes [`Handle::started`], [`Handle::draining`]
    /// and [`Handle::closed`] waiters without requesting cancellation. Work racing
    /// with this call is either rejected or counted by [`Drain::wait`].
    ///
    /// Keep the returned [`Drain`] alive while you update external state and
    /// wait for permits. Use [`Self::shutdown`] for a timed shutdown with an
    /// optional delay before closing admission.
    pub fn quiesce(self) -> Drain {
        self.state.close();

        Drain { lifecycle: self }
    }

    /// Turns off readiness on the first poll and waits for admitted work.
    ///
    /// A service still starting up skips the delay and never opens admission.
    /// The delay starts just before publishing [`Phase::Draining`]. The drain
    /// budget starts just before closing admission and waking [`Handle::closed`]
    /// waiters. Time spent notifying listeners counts toward each budget.
    /// When the timer expires, the controller counts the remaining permits.
    /// If none remain, it reports [`DrainOutcome::Drained`].
    ///
    /// Dropping this future, even before polling it, stops the service and
    /// requests cancellation. The controller never waits for cancelled workers
    /// to exit. Join them separately if their cleanup must finish before exit.
    ///
    /// A wait for a deadline that the clock never reaches stays pending, so a
    /// faulty clock can leave the shutdown unfinished. Drop the future to stop
    /// the service then.
    ///
    /// # Errors
    ///
    /// Returns [`TimeOverflow`] if a budget reaches past the range of the
    /// clock's [`Instant`](std::time::Instant). The service stops and requests
    /// cancellation then.
    ///
    /// # Panics
    ///
    /// Panics from [`Clock::now`], [`Clock::sleep_until`], or polling the
    /// returned sleep future propagate to the caller polling `shutdown`.
    /// Shutdown catches unwinding panics raised when it drops the sleep future.
    ///
    /// [`SystemClock`](crate::SystemClock) requires a Tokio runtime with time
    /// enabled when polling a future deadline. Keep that runtime running until
    /// the wait completes or you drop this future.
    pub async fn shutdown(
        self,
        clock: &(impl Clock + ?Sized),
        options: Shutdown,
    ) -> Result<DrainOutcome, TimeOverflow> {
        if self.state.phase() == Phase::Ready && !options.delay.is_zero() {
            let delay_start = clock.now();
            self.state.begin_delay();
            wait_for_budget(clock, delay_start, options.delay).await?;
        }

        let drain_start = clock.now();
        let drain = self.quiesce();

        tokio::select! {
            biased;
            () = drain.wait() => Ok(DrainOutcome::Drained),
            result = wait_for_budget(clock, drain_start, options.timeout) => {
                result?;

                // The last permit can drop while polling the timer. Admission is closed.
                match drain.lifecycle.state.in_flight() {
                    0 => Ok(DrainOutcome::Drained),
                    in_flight => Ok(DrainOutcome::TimedOut { in_flight }),
                }
            }
        }
    }
}

impl Default for Lifecycle {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Lifecycle {
    fn drop(&mut self) {
        self.state.stop();
    }
}

/// Owner of the controller after [`Lifecycle::quiesce`] closes admission.
///
/// The service stays in [`Phase::Draining`] until you drop this owner.
/// Dropping it publishes [`Phase::Stopped`] and requests cooperative
/// cancellation from any remaining workers without waiting for them to exit.
#[derive(Debug)]
#[must_use = "dropping the drain stops the service and requests cancellation"]
pub struct Drain {
    lifecycle: Lifecycle,
}

impl Drain {
    /// Waits until all permits have been released.
    ///
    /// Returns immediately if no permits remain, even on repeated calls.
    /// Join worker tasks separately to observe their results and any cleanup
    /// after they release their permits.
    ///
    /// Dropping the wait future leaves admission closed and lets you wait
    /// again without cancelling work. Keep the owner outside the cancellable
    /// operation. In `service.quiesce().wait().await`, the temporary owner
    /// drops when the statement finishes or the enclosing future is dropped.
    pub async fn wait(&self) {
        self.lifecycle.state.wait().await;
    }
}
