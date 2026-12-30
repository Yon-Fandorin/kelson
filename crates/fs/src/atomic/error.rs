use std::{error::Error, fmt, io};

/// Whether an atomic write or rename published the new name.
///
/// The message names the outcome only. [`Error::source`] returns the I/O error behind it.
///
/// Converting to an [`io::Error`] with `?` keeps the message and the underlying I/O error kind.
/// The kind alone cannot tell you whether publication succeeded. Match on `WriteError` before
/// conversion or call `error.downcast::<WriteError>()` on the converted error.
#[derive(Debug)]
#[non_exhaustive]
pub enum WriteError {
    /// The destination name was taken when [`create_private`](crate::create_private) or
    /// [`PrivateDir::rename_new`](crate::PrivateDir::rename_new) tried to publish.
    AlreadyExists(io::Error),

    /// The operation failed before publication, including temporary file creation failures.
    BeforePublish(io::Error),

    /// Publication succeeded but temporary file cleanup or directory sync failed. After a rename
    /// the entry has its new name.
    /// A temporary hard link may remain where a Unix file system made one to publish the file. If
    /// cleanup and sync both fail, this variant carries the cleanup error.
    /// Do not repeat a non-idempotent update such as incrementing a counter.
    AfterPublish(io::Error),
}

impl WriteError {
    /// Returns the I/O error behind this one, with its message and
    /// [`raw_os_error`](io::Error::raw_os_error).
    ///
    /// The conversion into an [`io::Error`] instead wraps this error: the result shows the message
    /// of the `WriteError` and has no code from the system. The cause no longer shows whether the
    /// new name was published, so match on [`AfterPublish`](Self::AfterPublish) first where that
    /// matters.
    pub fn into_cause(self) -> io::Error {
        match self {
            Self::AlreadyExists(error) | Self::BeforePublish(error) | Self::AfterPublish(error) => {
                error
            },
        }
    }

    fn io_error(&self) -> &io::Error {
        match self {
            Self::AlreadyExists(error) | Self::BeforePublish(error) | Self::AfterPublish(error) => {
                error
            },
        }
    }
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AlreadyExists(_) => "destination already exists",
            Self::BeforePublish(_) => "could not publish file",
            Self::AfterPublish(_) => "file already published but cleanup or directory sync failed",
        })
    }
}

impl Error for WriteError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(self.io_error())
    }
}

/// Keeps the [`ErrorKind`](io::ErrorKind) of the I/O error behind `error` and holds `error` itself,
/// which [`get_ref`](io::Error::get_ref) and `downcast` give back.
/// [`refusal`](crate::refusal()) still finds the reason of a refusal.
///
/// The message of the result is the one of the [`WriteError`], and the result has no
/// [`raw_os_error`](io::Error::raw_os_error), also if the error behind it has one. The cause, which
/// for a refusal says what to do, is the [`source`](Error::source) of the result, so print that
/// too.
///
/// If repeating an update would be a mistake, check for
/// [`AfterPublish`](WriteError::AfterPublish) before converting the error.
///
/// ```
/// use std::{io, path::Path};
///
/// use kelson_fs::{WriteError, write_private};
///
/// // Returns the problem of a save that was published but may not survive a crash.
/// fn save(path: &Path, bytes: &[u8]) -> io::Result<Option<io::Error>> {
///     match write_private(path, bytes) {
///         Ok(()) => Ok(None),
///         Err(WriteError::AfterPublish(warning)) => Ok(Some(warning)),
///         Err(error) => Err(error.into()),
///     }
/// }
/// #
/// # let root = tempfile::tempdir()?;
/// # assert!(save(&root.path().join("state"), b"1")?.is_none());
/// #
/// # Ok::<(), io::Error>(())
/// ```
impl From<WriteError> for io::Error {
    fn from(error: WriteError) -> Self {
        Self::new(error.io_error().kind(), error)
    }
}
