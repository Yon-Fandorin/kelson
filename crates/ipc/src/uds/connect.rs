use std::{io, path::Path};

use tokio::net::UnixStream;

/// Connects to a Unix socket and checks the server's user ID before returning the stream.
///
/// Supply a trusted absolute path in a private directory. Only
/// [`UdsListener::bind`](crate::UdsListener::bind) checks the directory. Keep it and its
/// ancestors stable and prevent concurrent replacement of the socket. The listener
/// owns the socket name.
///
/// Connecting reads no bytes and applies no framing or message limit.
/// If you cancel the connection attempt, the server may already have accepted it.
///
/// # Errors
///
/// Returns the socket or credential lookup error, or [`io::ErrorKind::PermissionDenied`]
/// if the server's user ID differs from the caller's effective user ID.
///
/// # Panics
///
/// Tokio panics if it cannot access an I/O driver to register the stream.
pub async fn connect_uds(path: impl AsRef<Path>) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(path).await?;
    kelson_auth::check_same_user(&stream)?;

    Ok(stream)
}
