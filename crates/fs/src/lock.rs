//! Locks on private paths, existing regular files, or caller-provided handles.

use std::{
    fs::{File, TryLockError},
    io::{self, ErrorKind},
    path::Path,
};

use crate::{
    platform::{Access, Directory, Target},
    private::open_or_create_at,
    refusal::{Refusal, refused_as},
};

/// How the holder shares access with other cooperating lock holders.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LockMode {
    /// Multiple readers may hold the lock at once.
    Shared,

    /// Only one holder may access the resource.
    Exclusive,
}

impl LockMode {
    fn access(self) -> Access {
        match self {
            Self::Shared => Access::SharedLock,
            Self::Exclusive => Access::ExclusiveLock,
        }
    }
}

/// An operating system lock that explicitly unlocks the file when dropped.
///
/// Use a separate lock file for coordination. On Windows an exclusive lock can
/// also block reads and writes through other handles to the locked file.
/// When opening a lock file on Windows, a sharing violation can trigger up to
/// three short retries. A persistent sharing violation is an I/O error.
///
/// A blocking acquisition can wait indefinitely, even if the same process
/// holds the conflicting lock. Avoid reacquiring a lock you hold. Run blocking
/// calls on a dedicated thread or a blocking pool in async applications.
///
/// Keep the lock file in place across calls. Removing or replacing it lets other processes
/// lock a different file. Dropping the guard leaves the file on disk and ignores unlock errors.
/// Bind the guard to a name such as `_guard`. A bare `let _ = ...` drops it immediately.
#[derive(Debug)]
#[must_use = "dropping the guard releases the lock"]
pub struct FileLock {
    file: File,
}

impl FileLock {
    /// Waits for a lock on a private file, creating an empty one if needed.
    ///
    /// # Errors
    ///
    /// Fails if opening, creating, validating or locking the private file fails. Returns
    /// [`NotFound`](io::ErrorKind::NotFound) only if the parent directory is missing. A lock file
    /// that is removed or replaced while the call uses it gives [`Other`](io::ErrorKind::Other)
    /// with [`Refusal::Changed`](crate::Refusal::Changed).
    /// The lock file may exist even after an error. Leave it in place when retrying.
    ///
    /// On Unix a signal can interrupt the wait if its handler lacks `SA_RESTART`.
    /// Retry on [`Interrupted`](io::ErrorKind::Interrupted).
    pub fn acquire(path: impl AsRef<Path>, mode: LockMode) -> io::Result<Self> {
        let target = Target::open(path.as_ref())?;

        acquire_at(&target, mode).map_err(|error| lock_failure(&target.directory, error))
    }

    /// Tries to acquire a private lock, creating the file if needed.
    ///
    /// Like [`File::try_lock`], this returns an error when another holder blocks the lock, so
    /// `?` never continues without it. Opening the file can take time, but this never waits for
    /// a lock holder to release it.
    ///
    /// # Errors
    ///
    /// Returns [`TryLockError::WouldBlock`] if another holder blocks the lock, and
    /// [`TryLockError::Error`] for the failures listed for [`Self::acquire`]. Leave the lock
    /// file in place even if this call fails.
    ///
    /// # Examples
    ///
    /// The message of [`TryLockError::Error`] does not include its cause. In a function that
    /// returns [`io::Result`], `?` keeps the cause and turns contention into
    /// [`WouldBlock`](io::ErrorKind::WouldBlock).
    ///
    /// ```
    /// use std::{io, path::Path};
    /// use kelson_fs::{FileLock, LockMode};
    ///
    /// fn single_instance(dir: &Path) -> io::Result<FileLock> {
    ///     let guard = FileLock::try_acquire(dir.join("server.lock"), LockMode::Exclusive)?;
    ///     Ok(guard)
    /// }
    /// #
    /// # fn main() -> io::Result<()> {
    /// #     let dir = tempfile::tempdir()?;
    /// #     let _guard = single_instance(dir.path())?;
    /// #     let second = single_instance(dir.path()).map(drop);
    /// #     assert_eq!(second.map_err(|error| error.kind()), Err(io::ErrorKind::WouldBlock));
    /// #
    /// #     Ok(())
    /// # }
    /// ```
    pub fn try_acquire(path: impl AsRef<Path>, mode: LockMode) -> Result<Self, TryLockError> {
        let target = Target::open(path.as_ref()).map_err(TryLockError::Error)?;

        try_acquire_at(&target, mode).map_err(|error| match error {
            TryLockError::Error(error) => {
                TryLockError::Error(lock_failure(&target.directory, error))
            },
            TryLockError::WouldBlock => TryLockError::WouldBlock,
        })
    }

    /// Locks an existing regular file without creating it or requiring private permissions.
    ///
    /// A shared lock opens the file read-only. An exclusive lock requires read and
    /// write access. Both modes require permission to list the parent directory.
    /// Use [`Self::from_file`] for a handle you already have.
    ///
    /// # Errors
    ///
    /// Fails if the file is absent, inaccessible, or cannot be locked. Returns
    /// [`NotFound`](io::ErrorKind::NotFound) for an absent file, also one that is removed while
    /// the call waits for the lock, and [`Other`](io::ErrorKind::Other) with
    /// [`Refusal::Changed`](crate::Refusal::Changed) for one that another file replaces
    /// meanwhile. The file and its immediate parent must not be symlinks or Windows reparse
    /// points.
    ///
    /// On Unix a signal can interrupt the wait if its handler lacks `SA_RESTART`.
    /// Retry on [`Interrupted`](io::ErrorKind::Interrupted).
    pub fn acquire_existing(path: impl AsRef<Path>, mode: LockMode) -> io::Result<Self> {
        let target = Target::open(path.as_ref())?;
        let file = target.open_existing(mode.access())?.file;

        Self::from_file(file, mode)?.check_path(&target)
    }

    /// Locks an already open, unlocked file. The caller controls how it was opened and validated.
    ///
    /// # Errors
    ///
    /// Returns the operating system error if locking fails.
    /// On Unix a signal can interrupt the wait if its handler lacks `SA_RESTART`.
    /// To retry on [`Interrupted`](io::ErrorKind::Interrupted), pass another handle.
    pub fn from_file(file: File, mode: LockMode) -> io::Result<Self> {
        match mode {
            LockMode::Shared => file.lock_shared()?,
            LockMode::Exclusive => file.lock()?,
        }

        Ok(Self { file })
    }

    /// Tries to lock an already open, unlocked file. Consumes the handle even on contention.
    ///
    /// # Errors
    ///
    /// Returns [`TryLockError::WouldBlock`] if another holder blocks the lock, and
    /// [`TryLockError::Error`] with the operating system error if locking fails for another
    /// reason.
    ///
    /// # Examples
    ///
    /// To stop waiting at a deadline, retry with a clone of a file you keep open. Neither the
    /// file nor any clone may already hold a lock. What happens if you lock the same open file
    /// twice depends on the platform.
    ///
    /// ```
    /// use std::{
    ///     fs::{File, TryLockError},
    ///     io, thread,
    ///     time::{Duration, Instant},
    /// };
    ///
    /// use kelson_fs::{FileLock, LockMode};
    ///
    /// fn lock_until(file: &File, deadline: Instant) -> io::Result<FileLock> {
    ///     loop {
    ///         match FileLock::try_from_file(file.try_clone()?, LockMode::Exclusive) {
    ///             Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
    ///                 thread::sleep(Duration::from_millis(10));
    ///             },
    ///             // At the deadline, `WouldBlock` becomes an `io::Error` of the same kind.
    ///             outcome => return Ok(outcome?),
    ///         }
    ///     }
    /// }
    /// #
    /// # fn main() -> io::Result<()> {
    /// #     let dir = tempfile::tempdir()?;
    /// #     let path = dir.path().join("state.lock");
    /// #     let open = || File::options().read(true).write(true).create(true).truncate(false).open(&path);
    /// #     let (file, holder) = (open()?, open()?);
    /// #     holder.lock()?;
    /// #     let busy = lock_until(&file, Instant::now() + Duration::from_millis(30)).map(drop);
    /// #     assert_eq!(busy.map_err(|error| error.kind()), Err(io::ErrorKind::WouldBlock));
    /// #     holder.unlock()?;
    /// #     let guard = lock_until(&file, Instant::now())?;
    /// #     assert!(holder.try_lock().is_err());
    /// #     drop(guard);
    /// #     holder.try_lock()?;
    /// #
    /// #     Ok(())
    /// # }
    /// ```
    pub fn try_from_file(file: File, mode: LockMode) -> Result<Self, TryLockError> {
        match mode {
            LockMode::Shared => file.try_lock_shared()?,
            LockMode::Exclusive => file.try_lock()?,
        }

        Ok(Self { file })
    }

    /// Borrows the locked handle. Do not unlock or relock it separately.
    pub fn file(&self) -> &File {
        &self.file
    }

    fn check_path(self, target: &Target<'_>) -> io::Result<Self> {
        target.directory.check_lock(target.name, &self.file)?;

        Ok(self)
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // A duplicate descriptor may outlive this guard.
        let _ = self.file.unlock();
    }
}

// Waits for a lock on the private file at a `Target`, creating it if needed.
pub fn acquire_at(target: &Target<'_>, mode: LockMode) -> io::Result<FileLock> {
    FileLock::from_file(open_or_create_at(target, mode.access())?, mode)?.check_path(target)
}

// Locks the private file at a `Target` without waiting, creating it if needed.
pub fn try_acquire_at(target: &Target<'_>, mode: LockMode) -> Result<FileLock, TryLockError> {
    let file = open_or_create_at(target, mode.access()).map_err(TryLockError::Error)?;

    FileLock::try_from_file(file, mode)?
        .check_path(target)
        .map_err(TryLockError::Error)
}

// Returns the error to report for a failed lock in `directory` that creates a missing file. Its
// `NotFound` means that the directory is gone or, if it is not, that the lock file was removed,
// which becomes a refusal for a change.
pub fn lock_failure(directory: &Directory, error: io::Error) -> io::Error {
    if error.kind() != ErrorKind::NotFound || directory.is_deleted() {
        return error;
    }

    refused_as(
        ErrorKind::Other,
        Refusal::Changed,
        format!("the lock file disappeared during acquisition: {error}"),
    )
}

#[cfg(all(test, unix))]
mod tests;
