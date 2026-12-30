use std::{
    future,
    pin::Pin,
    time::{Duration, Instant, SystemTime},
};

use tokio::time;

use crate::Clock;

/// A clock that reads wall time from the operating system and waits on Tokio's timer.
///
/// Poll a wait for a future deadline inside a Tokio runtime with its time driver enabled.
/// Keep the runtime that registered the timer running until the wait completes or you
/// drop it. Polling the wait on another runtime leaves the timer on the original runtime.
///
/// Tokio's paused clock affects [`now`](Clock::now) and [`sleep_until`](Clock::sleep_until)
/// but leaves [`wall_time`](Clock::wall_time) running. Paused time can differ between
/// runtimes. Use the same runtime from deadline calculation through the final poll.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        time::Instant::now().into_std()
    }

    fn wall_time(&self) -> SystemTime {
        SystemTime::now()
    }

    /// Waits until [`now`](Clock::now) reaches or passes `deadline`.
    ///
    /// Drop the future to cancel the wait.
    ///
    /// A wait never completes where the timer runs out of range: for a deadline within a
    /// millisecond of the end of [`Instant`], or with a paused Tokio clock advanced past the
    /// range of its timer. If the clock steps back, the wait can end late, by up to about twice
    /// the step.
    ///
    /// # Panics
    ///
    /// Panics if a poll creates the timer for a future deadline outside a Tokio runtime with its
    /// time driver enabled. Also panics if the runtime that registered the timer shuts down before
    /// the next poll, even when another runtime polls the wait.
    fn sleep_until(&self, deadline: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            let mut timer = deadline;
            let mut gap = Duration::from_millis(1);
            while self.now() < deadline {
                // Leave at least a millisecond for Tokio to round up the timer.
                let Some(later) = timer.checked_add(gap) else {
                    return future::pending().await;
                };

                time::sleep_until(timer.into()).await;

                // Tokio can fire early when the clock steps back. Doubling the gap
                // bounds the retries if every timer fires immediately.
                timer = later;
                gap = gap.saturating_mul(2);
            }
        })
    }
}
