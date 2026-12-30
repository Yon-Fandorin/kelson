use std::time::Duration;

/// How long to keep terminal deliveries before removing their original.
/// Use `Retention::default()` for one day after completion and 30 days after final failure.
#[derive(Clone, Copy, Debug)]
pub struct Retention {
    completed: Duration,
    failed: Duration,
}

impl Retention {
    /// Sets the two cleanup ages with `Retention::new(day, month)`.
    /// Ages beyond the journal timestamp range saturate at its maximum.
    /// A dead delivery that still blocks a key stays until released.
    pub fn new(completed: Duration, failed: Duration) -> Self {
        Self { completed, failed }
    }
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            completed: Duration::from_hours(24),
            failed: Duration::from_hours(24 * 30),
        }
    }
}

pub fn cutoffs(retention: &Retention, now: i64) -> (i64, i64) {
    let cutoff = |age: Duration| now - i64::try_from(age.as_nanos()).unwrap_or(i64::MAX);

    (cutoff(retention.completed), cutoff(retention.failed))
}
