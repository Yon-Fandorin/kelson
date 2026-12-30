use std::io;

use rustix::process::geteuid;
use tokio::net::UnixStream;

/// Checks that the socket peer's user ID matches the current effective user ID (Linux and macOS).
///
/// Call this after accepting or connecting and before sending or reading data.
/// Keep the socket in a private directory under your control.
///
/// The system records the user ID of a client when it connects and that of a server when it starts
/// to listen, so a later change of user in that process does not count.
///
/// In a Linux user namespace, the kernel reports all unmapped user IDs as one overflow ID,
/// usually 65534. Do not run the service under that ID in the namespace. This check would
/// accept every peer with an unmapped ID.
///
/// # Errors
///
/// Returns the OS error on credential lookup failure or
/// [`io::ErrorKind::PermissionDenied`] for another user. Discard the stream
/// on either error.
pub fn check_same_user(stream: &UnixStream) -> io::Result<()> {
    if stream.peer_cred()?.uid() != geteuid().as_raw() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "different peer user",
        ));
    }

    Ok(())
}
