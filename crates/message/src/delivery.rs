use std::{fmt, sync::Arc, time::Duration};

use crate::{ErrorRecord, Meta, Retry};

pub const DEAD: &str = "kelson.delivery.dead";
const MAX_LOGGED_GROUP_BYTES: usize = 128;

pub fn logged_group(group: &str) -> &str {
    &group[..group.floor_char_boundary(MAX_LOGGED_GROUP_BYTES)]
}

/// State of one delivery, as in `app.status(id).await? == Some(Status::Succeeded)`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Status {
    /// Waiting for a worker.
    Pending,

    /// Currently claimed by a worker.
    Running,

    /// The handler committed.
    Succeeded,

    /// A failure scheduled for retry.
    Failed,

    /// Deferred by the handler without consuming an attempt.
    Snoozed,

    /// Permanent error or exhausted retry budget.
    Dead,

    /// The command reached its deadline before the result could commit.
    Expired,

    /// A cancelled command.
    Cancelled,
}

/// Source of a delivery, as in `attempt.queue == Queue::Journal`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Queue {
    /// The dispatcher's in-memory queue.
    Memory,

    /// The attached SQLite or PostgreSQL journal.
    Journal,
}

/// Outcome of one delivery, including expiry before invocation. Its `Debug` output names the
/// error's kind and code only. Read `attempt.error.as_deref()` for the full record.
#[derive(Clone)]
#[non_exhaustive]
pub struct Delivery {
    /// Queue the message was taken from. Each queue assigns sequence numbers
    /// independently, so pass [`Meta::seq`] to a journal operation only for
    /// [`Queue::Journal`].
    pub queue: Queue,

    /// Headers of the input message.
    pub meta: Meta,

    /// Consumer group that received the message.
    pub group: String,

    /// Final state of this attempt.
    pub status: Status,

    /// Scheduled retry or snooze delay, if any.
    pub delay: Option<Duration>,

    /// Retry classification of the reported failure before the retry budget is applied.
    pub retry: Option<Retry>,

    /// Operational detail. Causes can contain sensitive data.
    pub error: Option<Arc<ErrorRecord>>,
}

impl fmt::Debug for Delivery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Delivery")
            .field("queue", &self.queue)
            .field("id", &self.meta.id)
            .field("group", &self.group)
            .field("topic", &self.meta.topic)
            .field("seq", &self.meta.seq)
            .field("attempt", &self.meta.attempt)
            .field("status", &self.status)
            .field("delay", &self.delay)
            .field("retry", &self.retry)
            .field("error_kind", &self.error.as_ref().map(|error| error.kind))
            .field("error_code", &self.error.as_ref().map(|error| &error.code))
            .finish_non_exhaustive()
    }
}
