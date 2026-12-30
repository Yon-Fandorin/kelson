//! Describes failures while reading or writing one NDJSON message.

use std::io;

use thiserror::Error;

use crate::CodecError;

/// Failure to read or write one newline-delimited JSON-RPC message.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum FrameError {
    /// The underlying stream failed.
    #[error(transparent)]
    Io(#[from] io::Error),
    /// The JSON-RPC message failed validation or exceeded the byte limit.
    #[error(transparent)]
    Codec(#[from] CodecError),
    /// A carriage return appeared outside a CRLF delimiter.
    #[error("unexpected carriage return in NDJSON message")]
    BareCarriageReturn,
    /// The stream ended inside a line, even if the JSON looked complete.
    #[error("expected a newline before the end of the stream")]
    Truncated,
    /// A previous write failed or was cancelled during I/O.
    #[error("NDJSON writer closed after an interrupted write")]
    WriterClosed,
}
