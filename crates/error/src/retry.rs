//! Retry decisions for message handlers.

/// Whether a message handler retries a failed message.
///
/// Later versions may add variants. When matching `Retry`, use a wildcard
/// arm and treat unknown variants as [`Retry::Backoff`]. The retry policy
/// still applies its attempt limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Retry {
    /// Retry with backoff. The scheduler stops at the configured attempt limit.
    Backoff,
    /// Do not retry; the message fails at once.
    Never,
}
