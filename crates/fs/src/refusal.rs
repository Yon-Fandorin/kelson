//! Says why a check of this crate refused something.

use std::{
    borrow::Cow,
    error::Error,
    fmt,
    fs::TryLockError,
    io::{self, ErrorKind},
    sync::Arc,
};

/// Why a check of this crate refused something. Read it from an error with
/// [`refusal`](crate::refusal()).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum Refusal {
    /// The file or directory belongs to another user.
    Owner,

    /// The document belongs to another group than its replacement would.
    Group,

    /// Unix permission bits let other users in.
    Mode,

    /// A macOS ACL denies deletion, or a Windows DACL does not give access to the process user
    /// alone or would change on replacement.
    Acl,

    /// The entry is not a regular file. The system itself refuses some opens, with no reason.
    /// On Windows, opening a directory as a file gives
    /// [`PermissionDenied`](ErrorKind::PermissionDenied) except in [`read_file`](crate::read_file)
    /// and [`read_file_if_exists`](crate::read_file_if_exists). On Unix the system refuses to open
    /// a directory to append to it or to lock it exclusively, as
    /// [`IsADirectory`](ErrorKind::IsADirectory), and any open of a socket.
    FileType,

    /// A component of the Unix path passed to `open_dir_nofollow` or `open_dir_nofollow_at`
    /// is a symbolic link.
    Symlink,

    /// The entry or its directory is a Windows reparse point, such as a symlink or a junction.
    ReparsePoint,

    /// The file has more than one hard link.
    HardLinks,

    /// The name or path cannot be used, such as a reserved name, a path where a file name is
    /// expected, or a name that Windows does not allow.
    InvalidName,

    /// The Windows path is not on a local disk.
    NotLocalDisk,

    /// The file system does not keep the requested owner, permission bits or ACL, or cannot
    /// rename without replacing.
    FileSystem,

    /// The bytes left to read exceed `max_bytes`. The error is
    /// [`FileTooLarge`](ErrorKind::FileTooLarge), which the system also returns, with no reason,
    /// for a write beyond the size it allows.
    SizeLimit,

    /// The directory that a [`PrivateDir`](crate::PrivateDir) holds was deleted.
    DirectoryDeleted,

    /// A file or directory changed while the call was using it. Trying again usually helps. Where
    /// a new directory was not empty, the message says to look at it first.
    Changed,
}

// What the `io::Error` of a refusal holds.
#[derive(Debug)]
struct Refused {
    reason: Refusal,
    message: Cow<'static, str>,
}

// Returns the error of a check by this crate, with a message that says what is wrong. It has no
// code from the system, unlike a denial by the system.
pub fn refused(reason: Refusal, message: &'static str) -> io::Error {
    refused_as(ErrorKind::PermissionDenied, reason, message)
}

// Returns a refusal like `refused` with a caller-supplied error kind.
pub fn refused_as(
    kind: ErrorKind,
    reason: Refusal,
    message: impl Into<Cow<'static, str>>,
) -> io::Error {
    let message = message.into();

    io::Error::new(kind, Refused { reason, message })
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for Refused {}

/// Returns why a check of this crate refused something, if `error` carries such a reason.
///
/// Pass an [`io::Error`], a [`WriteError`](crate::WriteError), a [`TryLockError`], or an error of
/// your own that keeps one of them as its source, also in a [`Box`] or an [`Arc`]. An [`io::Error`]
/// that wraps one of them, as `io::Error::other` does, is looked into as well.
///
/// Returns `None` for other errors, including system denials of access and
/// [`ErrorKind::NotFound`]. On Unix only `open_dir_nofollow` and `open_dir_nofollow_at`
/// report [`Refusal::Symlink`]. Other calls leave the system's symlink error intact.
///
/// # Examples
///
/// ```
/// use kelson_fs::{Refusal, private_metadata, refusal, write_private};
/// # let root = tempfile::tempdir()?;
/// # let dir = root.path();
///
/// write_private(dir.join("token"), b"secret")?;
/// std::fs::hard_link(dir.join("token"), dir.join("copy"))?;
///
/// let error = private_metadata(dir.join("token")).unwrap_err();
/// let next_step = match refusal(&error) {
///     Some(Refusal::HardLinks) => "remove the other name of the file",
///     Some(Refusal::Changed) => "try again",
///     // `Refusal` can gain variants, so the match needs a wildcard arm.
///     _ => "show the message",
/// };
///
/// assert_eq!(next_step, "remove the other name of the file");
/// #
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn refusal(error: &(dyn Error + 'static)) -> Option<Refusal> {
    let mut cause = error;
    loop {
        if let Some(refused) = cause.downcast_ref::<Refused>() {
            return Some(refused.reason);
        }

        cause = match held(cause) {
            Some(held) => held,
            None => cause.source()?,
        };
    }
}

// Returns what `error` holds without giving it as its source.
fn held<'a>(error: &'a (dyn Error + 'static)) -> Option<&'a (dyn Error + 'static)> {
    if let Some(error) = downcast_through::<io::Error>(error) {
        return error.get_ref().map(|held| held as _);
    }

    if let Some(TryLockError::Error(error)) = downcast_through::<TryLockError>(error) {
        return Some(error);
    }

    if let Some(error) = error.downcast_ref::<Arc<dyn Error>>() {
        return Some(error.as_ref());
    }

    if let Some(error) = error.downcast_ref::<Arc<dyn Error + Send>>() {
        return Some(error.as_ref());
    }

    if let Some(error) = error.downcast_ref::<Arc<dyn Error + Sync>>() {
        return Some(error.as_ref());
    }

    error
        .downcast_ref::<Arc<dyn Error + Send + Sync>>()
        .map(|error| error.as_ref() as _)
}

// Returns `error` as a `T`, also when it is a `Box` or an `Arc` of one. Those hand `source` on to
// the `T`, which skips what an `io::Error` or a `TryLockError` holds.
fn downcast_through<'a, T: Error + 'static>(error: &'a (dyn Error + 'static)) -> Option<&'a T> {
    error
        .downcast_ref::<T>()
        .or_else(|| error.downcast_ref::<Box<T>>().map(Box::as_ref))
        .or_else(|| error.downcast_ref::<Arc<T>>().map(Arc::as_ref))
}
