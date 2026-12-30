/// Outcome of a command cancellation request, as in `app.cancel(id).await? ==
/// CancelDecision::Cancelled`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[must_use]
#[non_exhaustive]
pub enum CancelDecision {
    /// The command is now cancelled or was already cancelled.
    Cancelled,

    /// The running command received a cancellation request and still holds its key.
    Requested,

    /// The running command already had a cancellation request.
    AlreadyRequested,

    /// The command has reached another terminal state or the memory queue has
    /// started committing its outputs.
    TooLate,
}
