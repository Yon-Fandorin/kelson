use std::fmt;

/// One NDJSON line borrowed by
/// [`ConnectionBuilder::inspect_lines`](crate::ConnectionBuilder::inspect_lines). Only the LF is
/// omitted. The bytes can contain secrets, so `Debug` shows only the direction.
#[derive(Clone, Copy)]
pub enum Line<'a> {
    /// Encoded bytes just before the connection writes them.
    Sent(&'a [u8]),
    /// Bytes from the peer before decoding, including any trailing CR.
    Received(&'a [u8]),
}

impl fmt::Debug for Line<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sent(_) => f.debug_tuple("Sent").finish_non_exhaustive(),
            Self::Received(_) => f.debug_tuple("Received").finish_non_exhaustive(),
        }
    }
}
