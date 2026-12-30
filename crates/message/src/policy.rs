//! Defaults and validation for queued message delivery policies.

use std::{num::NonZeroU32, time::Duration};

use crate::{Error, Kind, Message, Result};

pub const DEFAULT_RETRIES: u32 = 25;
pub const MAX_DELAY: Duration = Duration::from_hours(36_500 * 24);

/// Treatment of later deliveries on a key after a final failure.
/// Use `policy.on_exhausted(OnExhausted::Block)` to hold the key.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum OnExhausted {
    /// Lets the next delivery start.
    #[default]
    Skip,

    /// Keeps later deliveries waiting until the key is released or the failed job succeeds.
    /// If the journal cannot read the original message, it marks the delivery dead
    /// and releases the key even under this policy.
    Block,
}

/// Participation in ordering within a consumer group and store.
/// Use `policy.ordering(Ordering::None)` to ignore the key.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum Ordering {
    /// Serializes deliveries on the same key across topics.
    #[default]
    Key,

    /// Ignores the key, including keys held by other deliveries.
    None,
}

/// Attempt, retry and ordering settings for a queued message type.
///
/// Start with [`Self::for_message`] to keep the message's retry budget.
///
/// Each duration must be positive and at most 36,500 days. `max_delay` must be at least
/// as long as `backoff`, and `max_retries` must be less than `u32::MAX`.
///
/// ```
/// use std::{num::NonZeroU32, time::Duration};
/// use kelson_message::{DeliveryPolicy, OnExhausted, Ordering};
///
/// let policy = DeliveryPolicy::default()
///     .max_retries(3)
///     .backoff(Duration::from_secs(2))
///     .max_delay(Duration::from_secs(60))
///     .attempt_timeout(Some(Duration::from_secs(30)))
///     .warn_after(Some(Duration::from_secs(10)))
///     .max_interruptions(NonZeroU32::new(2))
///     .on_exhausted(OnExhausted::Block)
///     .ordering(Ordering::Key);
/// assert_eq!(policy.max_retries, 3);
/// ```
/// Use a method or assign the corresponding field to override a setting.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct DeliveryPolicy {
    /// Number of retries after the first attempt. Zero disables retries.
    pub max_retries: u32,

    /// Initial delay before a retry.
    pub backoff: Duration,

    /// Upper bound on computed retry delays. Explicit snoozes have their own duration.
    pub max_delay: Duration,

    /// Time limit for each handler call. External work may outlive a timed-out attempt.
    pub attempt_timeout: Option<Duration>,

    /// Time after which to report a slow attempt. A warning leaves the handler running.
    pub warn_after: Option<Duration>,

    /// Whether a final failure holds its key.
    pub on_exhausted: OnExhausted,

    /// Participation in per-key ordering.
    pub ordering: Ordering,

    /// Consecutive interruptions that cause a final failure. `None` disables the limit.
    pub max_interruptions: Option<NonZeroU32>,
}

impl Default for DeliveryPolicy {
    fn default() -> Self {
        Self {
            max_retries: DEFAULT_RETRIES,
            backoff: Duration::from_secs(1),
            max_delay: Duration::from_hours(6),
            attempt_timeout: None,
            warn_after: Some(Duration::from_mins(5)),
            on_exhausted: OnExhausted::Skip,
            ordering: Ordering::Key,
            max_interruptions: NonZeroU32::new(3),
        }
    }
}

impl DeliveryPolicy {
    /// Builds the defaults with the budget from `#[command(retry(max = N))]`
    /// or the corresponding event attribute.
    pub fn for_message<M: Message>() -> Self {
        Self {
            max_retries: M::RETRY_MAX,
            ..Self::default()
        }
    }

    /// Sets [`max_retries`](field@Self::max_retries), the retries after the
    /// first attempt.
    #[must_use]
    pub fn max_retries(mut self, max_retries: u32) -> Self {
        self.max_retries = max_retries;

        self
    }

    /// Sets [`backoff`](field@Self::backoff), the first retry delay.
    #[must_use]
    pub fn backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff;

        self
    }

    /// Sets [`max_delay`](field@Self::max_delay), the cap on computed retry
    /// delays.
    #[must_use]
    pub fn max_delay(mut self, max_delay: Duration) -> Self {
        self.max_delay = max_delay;

        self
    }

    /// Sets [`attempt_timeout`](field@Self::attempt_timeout), the time limit
    /// of each handler call. `None` sets no limit.
    #[must_use]
    pub fn attempt_timeout(mut self, attempt_timeout: Option<Duration>) -> Self {
        self.attempt_timeout = attempt_timeout;

        self
    }

    /// Sets [`warn_after`](field@Self::warn_after), how long one attempt of a
    /// queued delivery runs before it is reported as slow. `None` turns the
    /// warning off.
    #[must_use]
    pub fn warn_after(mut self, warn_after: Option<Duration>) -> Self {
        self.warn_after = warn_after;

        self
    }

    /// Sets [`on_exhausted`](field@Self::on_exhausted), whether a dead message
    /// holds its key.
    #[must_use]
    pub fn on_exhausted(mut self, on_exhausted: OnExhausted) -> Self {
        self.on_exhausted = on_exhausted;

        self
    }

    /// Sets [`ordering`](field@Self::ordering), the participation in per-key
    /// ordering.
    #[must_use]
    pub fn ordering(mut self, ordering: Ordering) -> Self {
        self.ordering = ordering;

        self
    }

    /// Sets [`max_interruptions`](field@Self::max_interruptions), how many
    /// consecutive interruptions end a delivery. `None` sets no limit.
    ///
    /// `NonZeroU32::new(0)` returns `None`, which removes the limit. Check a
    /// count read from configuration first if zero there means something else.
    #[must_use]
    pub fn max_interruptions(mut self, max_interruptions: Option<NonZeroU32>) -> Self {
        self.max_interruptions = max_interruptions;

        self
    }
}

pub fn validate(policy: DeliveryPolicy) -> Result<()> {
    let invalid = |d: Duration| d.is_zero() || d > MAX_DELAY;
    if policy.max_retries == u32::MAX
        || invalid(policy.backoff)
        || policy.max_delay < policy.backoff
        || invalid(policy.max_delay)
        || policy.attempt_timeout.is_some_and(invalid)
        || policy.warn_after.is_some_and(invalid)
    {
        return Err(Error::from_kind(Kind::InvalidArgument).context("invalid delivery policy"));
    }

    Ok(())
}
