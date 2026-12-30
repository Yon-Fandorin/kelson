//! A clock for testing deadlines without waiting for real time.
//!
//! Enable the `testkit` feature on your `kelson-time` dev-dependency.
//! Pass a clone of [`FakeClock`] to the service and keep the original to advance time.
//! Each test can use its own clock. Put this example in your project's
//! `tests/clock.rs` and run `cargo test`. It needs no async runtime.
//!
//! ```rust,test_harness
//! use std::{
//!     pin::pin,
//!     task::{Context, Poll, Waker},
//!     time::Duration,
//! };
//!
//! use kelson_time::{Clock, TimeOverflow, testkit::FakeClock};
//!
//! #[test]
//! fn retry_waits_for_the_deadline() -> Result<(), TimeOverflow> {
//!     let clock = FakeClock::new();
//!     let service = clock.clone();
//!     let deadline = service.now() + Duration::from_secs(30);
//!     let mut wait = pin!(service.sleep_until(deadline));
//!     let mut context = Context::from_waker(Waker::noop());
//!
//!     clock.advance(Duration::from_secs(29))?;
//!     assert_eq!(wait.as_mut().poll(&mut context), Poll::Pending);
//!     clock.advance(Duration::from_secs(1))?;
//!     assert_eq!(wait.poll(&mut context), Poll::Ready(()));
//!
//!     Ok(())
//! }
//! ```
//!
//! Set the deadline before advancing time. If a spawned task computes its own
//! deadline, wait for it to signal that it has done so. Advancing the clock
//! wakes waiting tasks. Await their handles to see their results.

use std::{
    pin::Pin,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use tokio::sync::watch;

use crate::{Clock, TimeOverflow};

/// A clock that moves only when a test calls [`advance`](Self::advance)
/// or [`set_wall`](Self::set_wall).
///
/// Clones share time and wake each other's sleepers. Advancing time lets the
/// executor poll those tasks again. It does not run them to completion.
#[derive(Clone, Debug)]
pub struct FakeClock {
    time: watch::Sender<TimeState>,
}

impl FakeClock {
    /// Starts a new clock with wall time set to the Unix epoch.
    pub fn new() -> Self {
        Self::at(UNIX_EPOCH)
    }

    /// Starts a new clock at the given wall time.
    pub fn at(wall_time: SystemTime) -> Self {
        let start = Instant::now();
        let time = watch::Sender::new(TimeState {
            base_instant: start,
            base_wall_time: wall_time,
            now: start,
            wall_time,
        });

        Self { time }
    }

    /// Moves both clocks forward and notifies tasks waiting on this clock.
    ///
    /// A zero duration leaves sleepers undisturbed.
    ///
    /// # Errors
    ///
    /// Returns [`TimeOverflow`] without changing either reading if the new
    /// instant or wall time is outside the platform's range.
    pub fn advance(&self, by: Duration) -> Result<(), TimeOverflow> {
        if by.is_zero() {
            return Ok(());
        }

        let advanced = self.time.send_if_modified(|time| {
            let Some(now) = time.now.checked_add(by) else {
                return false;
            };

            let Some(wall_time) = time.wall_time_at(now) else {
                return false;
            };

            time.now = now;
            time.wall_time = wall_time;

            true
        });

        advanced.then_some(()).ok_or(TimeOverflow)
    }

    /// Sets wall time for all clones without moving [`Clock::now`].
    ///
    /// Like [`Self::at`], this accepts times before the Unix epoch.
    ///
    /// A change wakes sleepers, but it cannot satisfy a monotonic deadline.
    /// A wall time near the end of the range can keep a later deadline out of
    /// reach, since [`Self::advance`] then fails. Setting the current wall time
    /// leaves sleepers undisturbed and preserves any fraction of a wall clock
    /// tick accumulated by [`Self::advance`].
    pub fn set_wall(&self, at: SystemTime) {
        self.time.send_if_modified(|time| {
            if at == time.wall_time {
                return false;
            }

            time.base_instant = time.now;
            time.base_wall_time = at;
            time.wall_time = at;

            true
        });
    }
}

impl Default for FakeClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.time.borrow().now
    }

    fn wall_time(&self) -> SystemTime {
        self.time.borrow().wall_time
    }

    /// Waits until [`now`](Clock::now) reaches or passes `deadline`.
    ///
    /// Drop the future to cancel the wait. A deadline that
    /// [`advance`](FakeClock::advance) cannot reach without leaving the
    /// platform's range stays pending.
    fn sleep_until(&self, deadline: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            let mut changes = self.time.subscribe();
            while changes.borrow_and_update().now < deadline {
                // Borrowing the sender keeps the channel open for the entire wait.
                let _ = changes.changed().await;
            }
        })
    }
}

#[derive(Debug)]
struct TimeState {
    base_instant: Instant,
    base_wall_time: SystemTime,
    now: Instant,
    wall_time: SystemTime,
}

impl TimeState {
    fn wall_time_at(&self, instant: Instant) -> Option<SystemTime> {
        // Convert total elapsed time so repeated steps smaller than the
        // platform's wall clock resolution still add up.
        let elapsed = instant.saturating_duration_since(self.base_instant);

        self.base_wall_time.checked_add(elapsed)
    }
}
