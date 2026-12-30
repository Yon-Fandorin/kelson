use thiserror::Error;

use crate::ConnectionError;

/// Failure to receive without waiting on a [connection](crate::Connection::try_recv)
/// or a [call stream](crate::CallStream::try_recv).
#[derive(Clone, Debug, Error)]
#[non_exhaustive]
pub enum TryRecvError {
    /// No message is available to this receiver right now.
    #[error("no message available")]
    Empty,
    /// The error that `recv` would return.
    #[error(transparent)]
    Connection(#[from] ConnectionError),
}
