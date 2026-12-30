use serde::{Serialize, de::DeserializeOwned};

use crate::policy::DEFAULT_RETRIES;

/// How the dispatcher delivers a message, as in `entry.kind == MessageKind::Command`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum MessageKind {
    /// One delivery per subscribed group.
    Event,

    /// One queued delivery to the application group.
    Command,

    /// One direct invocation with a reply.
    Request,
}

/// A versioned message. Deriving [`Event`](trait@Event), [`Command`](trait@Command) or
/// [`Request`](trait@Request) also implements this trait, so `BuildReport::TOPIC` identifies its
/// route.
pub trait Message: Serialize + DeserializeOwned + Send + Sync + 'static {
    /// Response type, or `()` for queued deliveries.
    type Reply: Send + 'static;

    /// Delivery semantics.
    const KIND: MessageKind;

    /// Stable topic or request method.
    const TOPIC: &'static str;

    /// Schema version, starting at one.
    const VERSION: u32 = 1;

    /// Maximum concurrent handlers for this topic and version in each group.
    /// The memory queue and journal share the group's slots.
    const CONCURRENCY: usize = 10;

    /// Whether queued messages use the attached journal. Requests always run directly.
    const DURABLE: bool = true;

    /// Retry budget after the first attempt. Zero disables retries.
    const RETRY_MAX: u32 = DEFAULT_RETRIES;

    /// Returns the ordering key. With [`Ordering::Key`](crate::Ordering::Key), the key
    /// serializes deliveries across topics within one group and one store.
    fn key(&self) -> Option<String> {
        None
    }
}

/// A notification for each subscribed group, as in `#[event(topic = "report.built", concurrency =
/// 2)]`.
/// Non-durable events enter memory immediately, even if the publisher later fails.
pub trait Event: Message<Reply = ()> {}

/// A job for one handler, as in `#[command(topic = "report.build", retry(max = 3))]`.
/// Non-durable commands enter memory when the sending handler commits.
pub trait Command: Message<Reply = ()> {}

/// A direct call with an independent commit and an optional stream of items.
/// Use `#[request(method = "report.get", response = Report, stream = Part)]`.
pub trait Request: Message {
    /// Stream item type, or `()` when omitted.
    type Stream: Send + Sync + 'static;
}
