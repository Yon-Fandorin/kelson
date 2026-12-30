use std::{
    fmt, future,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

/// A source of monotonic time for deadlines and wall time for timestamps.
///
/// The trait can be used as `dyn Clock`, so a service can hold an `Arc<dyn Clock>` instead
/// of taking a type parameter for its clock. References, `Box` and `Arc` forward every
/// method to the underlying clock, including overrides of [`deadline_at`](Self::deadline_at)
/// and [`sleep`](Self::sleep).
///
/// A wait has no error result. A wait whose deadline the clock never reaches stays pending,
/// so a faulty clock can leave the workers and the shutdown that wait on it stopped.
pub trait Clock: Send + Sync {
    /// Returns a monotonic instant. Compare instants only within the same clock.
    fn now(&self) -> Instant;

    /// Returns the current wall time for records that outlive the process.
    /// The system clock can move backwards.
    fn wall_time(&self) -> SystemTime;

    /// Converts a wall time to a monotonic deadline.
    ///
    /// Reads [`now`](Self::now) before [`wall_time`](Self::wall_time) so the time between
    /// reads cannot extend the wait. Returns that instant if `wall` has already passed,
    /// or `None` if the deadline exceeds the range of [`Instant`]. Later changes to the
    /// wall clock leave the deadline unchanged.
    ///
    /// ```
    /// use std::time::SystemTime;
    ///
    /// use kelson_time::{Clock, TimeOverflow};
    ///
    /// async fn wait_for_expiry(clock: &dyn Clock, expiry: SystemTime) -> Result<(), TimeOverflow> {
    ///     let deadline = clock.deadline_at(expiry).ok_or(TimeOverflow)?;
    ///     clock.sleep_until(deadline).await;
    ///
    ///     Ok(())
    /// }
    /// ```
    fn deadline_at(&self, wall: SystemTime) -> Option<Instant> {
        let now = self.now();

        now.checked_add(wall.duration_since(self.wall_time()).unwrap_or_default())
    }

    /// Waits until [`now`](Self::now) reaches or passes `deadline`.
    ///
    /// A deadline that has already passed needs no wait. A deadline that the clock cannot
    /// reach never completes. Drop the future to cancel the wait. Check the implementation's
    /// runtime requirements.
    fn sleep_until(&self, deadline: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;

    /// Waits for `duration`, counted from the [`now`](Self::now) of this call.
    ///
    /// The call sets the deadline, even if you poll the future later. A duration too long to
    /// add to `now` never completes.
    ///
    /// # Panics
    ///
    /// The default implementation delegates to [`sleep_until`](Self::sleep_until).
    /// With [`SystemClock`](crate::SystemClock), polling panics if it creates a timer for a
    /// future deadline without a Tokio time driver or if the runtime that registered the
    /// timer has shut down.
    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        match self.now().checked_add(duration) {
            Some(deadline) => self.sleep_until(deadline),
            None => Box::pin(future::pending()),
        }
    }
}

// Forward default methods too so pointers preserve the clock's overrides.
macro_rules! forward_clock {
    ($pointer:ty) => {
        impl<C: Clock + ?Sized> Clock for $pointer {
            fn now(&self) -> Instant {
                (**self).now()
            }

            fn wall_time(&self) -> SystemTime {
                (**self).wall_time()
            }

            fn deadline_at(&self, wall: SystemTime) -> Option<Instant> {
                (**self).deadline_at(wall)
            }

            fn sleep_until(
                &self,
                deadline: Instant,
            ) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
                (**self).sleep_until(deadline)
            }

            fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
                (**self).sleep(duration)
            }
        }
    };
}

forward_clock!(&C);
forward_clock!(Box<C>);
forward_clock!(Arc<C>);

// Formatting reads nothing from the clock, so it cannot reenter a lock that the clock takes.
impl fmt::Debug for dyn Clock + '_ {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Clock").finish_non_exhaustive()
    }
}
