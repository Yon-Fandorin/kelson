use std::time::Duration;

/// Budgets that control the timing of a graceful shutdown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Shutdown {
    /// Time admission stays open after readiness turns off. It defaults to zero.
    pub delay: Duration,

    /// Limit on the wait for permits after admission closes. It defaults to 30
    /// seconds.
    pub timeout: Duration,
}

impl Shutdown {
    /// Sets the `delay` before admission closes and the `timeout` for the drain
    /// that follows. Zero skips the corresponding wait.
    ///
    /// [`Lifecycle::shutdown`](crate::Lifecycle::shutdown) checks each budget when it needs to
    /// wait. An unrepresentable deadline returns [`TimeOverflow`](crate::TimeOverflow). In
    /// particular, [`Duration::MAX`] does not mean an unlimited wait.
    pub const fn new(delay: Duration, timeout: Duration) -> Self {
        Self { delay, timeout }
    }
}

impl Default for Shutdown {
    fn default() -> Self {
        Self::new(Duration::ZERO, Duration::from_secs(30))
    }
}
