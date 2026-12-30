use std::{
    fs, io,
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::UnixListener as StdListener,
    },
    path::Path,
};

use rustix::process::geteuid;
use tokio::{
    net::{UnixListener, UnixStream},
    runtime::Handle,
};

use super::socket_path::SocketPath;

/// Unix socket listener for processes with the same effective user ID.
///
/// Pass an absolute socket path in a private directory (mode 0700) as the
/// first argument. This server accepts one client and echoes one byte.
///
/// ```no_run
/// use kelson_ipc::{UdsListener, tokio::{self, io::{AsyncReadExt, AsyncWriteExt}}};
///
/// #[tokio::main(flavor = "current_thread")]
/// async fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let path = std::env::args_os().nth(1).ok_or("missing socket path")?;
///     let listener = UdsListener::bind(path)?;
///     let mut peer = listener.accept().await?;
///     listener.close()?;
///
///     let byte = peer.read_u8().await?;
///     peer.write_u8(byte).await?;
///     Ok(())
/// }
/// ```
#[derive(Debug)]
pub struct UdsListener {
    listener: UnixListener,
    path: SocketPath,
}

impl UdsListener {
    /// Binds a new socket with mode 0600 inside a private directory.
    ///
    /// Supply an absolute path in a directory owned by the effective user
    /// with no group or other permissions (typically 0700). The directory
    /// itself must not be a symlink. Keep the directory and its ancestors
    /// stable and under your control. Do not replace the socket path during
    /// binding or cleanup.
    /// Mode checks do not inspect additional access control lists.
    ///
    /// Use a Tokio runtime with I/O enabled. Binding and cleanup perform
    /// synchronous filesystem operations. Drop attempts to unlink the socket.
    /// Use [`Self::close`] to observe cleanup errors.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsuitable directory, a missing Tokio runtime, an
    /// occupied path or a failure to create, protect or register the socket.
    ///
    /// If the new socket's path cannot be read right after binding, the error
    /// keeps the kind of that failure and says that the socket name may remain.
    /// `bind` leaves the name in place because it cannot confirm that the name
    /// still refers to its own socket. Before binding the same path again,
    /// keep other processes from replacing the path. If the path no longer
    /// exists, bind again. Remove what remains only after confirming that it
    /// is the unused socket you manage. Leave a regular file, a symlink or an
    /// entry whose owner is unclear in place.
    ///
    /// # Panics
    ///
    /// Tokio panics if the current runtime has its I/O driver disabled.
    pub fn bind(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();

        bind_inspecting(path, || fs::symlink_metadata(path))
    }

    /// Accepts one connection and returns an unsplit stream after checking the peer's user ID.
    ///
    /// Accepting reads no bytes and applies no framing or message limit.
    /// Cancelling a pending accept leaves the next connection available.
    /// The stream stays open when the listener closes.
    ///
    /// # Errors
    ///
    /// A socket or credential lookup failure returns an I/O error. A peer
    /// with a different user ID causes [`io::ErrorKind::PermissionDenied`].
    /// The listener stays open.
    ///
    /// # Panics
    ///
    /// Poll this future on a Tokio runtime with I/O enabled. Tokio panics
    /// if it cannot access an I/O driver to register the accepted stream.
    pub async fn accept(&self) -> io::Result<UnixStream> {
        let (stream, _) = self.listener.accept().await?;
        kelson_auth::check_same_user(&stream)?;

        Ok(stream)
    }

    /// Stops accepting connections and removes the socket name.
    /// Existing peers can finish their exchanges. A missing name counts as success.
    ///
    /// # Errors
    ///
    /// Returns an error if cleanup fails. If the file type, device or inode
    /// changed, this leaves the replacement in place and returns an error.
    /// Drop does not retry a failed close.
    pub fn close(self) -> io::Result<()> {
        drop(self.listener);

        self.path.remove()
    }
}

// Binds as `bind` does and reads the new socket's metadata through
// `inspect`, so that a test can make the read fail.
fn bind_inspecting(
    path: &Path,
    inspect: impl FnOnce() -> io::Result<fs::Metadata>,
) -> io::Result<UdsListener> {
    check_directory(path)?;
    Handle::try_current().map_err(io::Error::other)?;

    let listener = StdListener::bind(path)?;
    // Cleanup removes the name only while it still has the device and
    // inode read here. Without them the name cannot be told from a
    // replacement, so it stays in place.
    let metadata = inspect().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "bound the socket but could not read its path, so the socket name may remain: {error}"
            ),
        )
    })?;

    let socket_path = SocketPath::capture(path, &metadata);
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    let listener = UnixListener::from_std(listener)?;

    Ok(UdsListener {
        listener,
        path: socket_path,
    })
}

fn check_directory(path: &Path) -> io::Result<()> {
    if !path.is_absolute() || path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected an absolute socket path",
        ));
    }

    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let dir = fs::symlink_metadata(parent)?;
    if !dir.is_dir() || dir.uid() != geteuid().as_raw() || dir.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "expected a private socket directory",
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests;
