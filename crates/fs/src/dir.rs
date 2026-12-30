//! Files in a private directory that is opened once and then named one at a time.

#[cfg(unix)]
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::{
    ffi::{OsStr, OsString},
    fs::{File, Metadata, TryLockError},
    io::{self, ErrorKind},
    path::Path,
};

use crate::{
    FileLock, LockMode, WriteError,
    atomic::{create_at, rename_new_at, write_at},
    lock::{acquire_at, lock_failure, try_acquire_at},
    missing::none_if_missing,
    platform::{Access, Directory, Entries, Target, directory_itself, is_reserved_name},
    private::{open_or_create_at, read_at},
};

/// A private directory that is opened once.
///
/// Its methods take a file name and keep working on the opened directory, even if the path later
/// names another one. Use it when several calls must see the same directory, such as a lock and the
/// files it protects. It also lists its names, renames an entry to a free name, and creates and
/// opens private directories inside it.
///
/// A method whose documentation names a path function does what that function does, with these
/// differences.
///
/// - A name is one file name. A path, `..` or a [reserved name](crate::is_reserved_name) is
///   [`InvalidInput`](ErrorKind::InvalidInput), except that [`remove_file`](Self::remove_file) and
///   [`remove_file_if_exists`](Self::remove_file_if_exists) accept reserved names. On Windows
///   device names such as `CON` or `aux.txt` are refused too.
/// - Every method except [`sync_all`](Self::sync_all) first checks the directory as
///   [`check_private_dir`](crate::check_private_dir) does.
/// - If the directory has been deleted, those methods fail with [`Other`](ErrorKind::Other), so a
///   deleted directory does not look like a missing file.
///
/// # Platform differences
///
/// On Unix the directory can be moved or replaced while it is open. `AsFd` and `TryFrom<OwnedFd>`
/// are available on Unix only.
///
/// On macOS a call that makes a file or directory reaches its ACL by path. It needs permission
/// to search every parent of the directory, and the directory's absolute path followed by the
/// name must be shorter than 1,024 bytes. This also applies to the temporary file that a write
/// creates and to the temporary directory that [`create_private_dir`](Self::create_private_dir)
/// creates, whose names are 12 bytes long.
///
/// On Windows the directory and its real parent directories cannot be renamed or deleted while it
/// is open. A junction or link in the path can still change, and `PrivateDir` keeps the directory
/// it resolved when it was opened. Other programs can still delete the files in it. A directory
/// from [`open_dir`](Self::open_dir) holds its parent directories in the same way, also after the
/// `PrivateDir` it came from is dropped.
///
/// # Leftover temporary files
///
/// A process that is killed while it writes can leave a `~*.KFS` file behind, and on macOS and
/// Windows one that is killed while it creates a directory can leave a `~*.KFS` directory.
/// [`remove_leftovers`](Self::remove_leftovers) removes them.
///
/// It would also remove the temporary file or directory of a write under way, so call it only while
/// holding an exclusive lock that every writer takes for each write to the directory, including a
/// call that creates a directory, another lock file or a file to append to for the first time. If
/// several locks divide the writes to one directory, hold them all, or give each store a
/// [subdirectory](Self::open_or_create_dir) of its own.
///
/// Creating the file of that exclusive lock writes a temporary file too, before anyone holds the
/// lock. On Windows removing that one can fail while it is written, and on a Unix file system that
/// cannot rename without replacing its removal can make the call that creates the lock fail. On
/// these, create the lock file before the writers start.
///
/// # Examples
///
/// ```
/// use std::io;
///
/// use kelson_fs::{LockMode, PrivateDir};
/// # let root = tempfile::tempdir()?;
/// # let path = root.path().join("state");
/// # kelson_fs::create_private_dir(&path)?;
///
/// let dir = PrivateDir::open(&path)?;
/// // Stops here if another process holds the lock. The message of a `TryLockError` leaves out
/// // the cause of a failure, so turn it into an `io::Error` first.
/// let _guard = dir
///     .try_lock("server.lock", LockMode::Exclusive)
///     .map_err(io::Error::from)?;
/// dir.write_private("server.json", "{}")?;
/// assert_eq!(dir.read_private("server.json", 1024)?, b"{}");
///
/// dir.remove_file("server.json")?;
/// dir.sync_all()?;
/// #
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct PrivateDir {
    directory: Directory,
}

impl PrivateDir {
    /// Opens a directory that passes [`check_private_dir`](crate::check_private_dir).
    ///
    /// On Windows it must be on a local drive. A mapped network drive can pass
    /// `check_private_dir` but is refused here.
    ///
    /// # Errors
    ///
    /// Fails if the directory is missing, is a symlink or reparse point, or is not private.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::checked(Directory::open_held(directory_itself(path.as_ref()))?)
    }

    /// Lists files, directories and links in file system order, skipping `.`, `..` and
    /// [reserved temporary names](crate::is_reserved_name). Each call starts over.
    ///
    /// A directory with only temporary entries looks empty here. To check whether the
    /// directory is empty, use [`names_with_leftovers`](Self::names_with_leftovers).
    ///
    /// The directory is read while you iterate, so you can stop early to bound how many names you
    /// accept. A name that is added, removed or renamed meanwhile may or may not be listed. If you
    /// need the names as they are at one time, hold the lock that the writers take.
    ///
    /// # Errors
    ///
    /// Fails if the directory does not pass the check or cannot be opened for listing. An item is
    /// an error if reading fails, and the iteration ends after it. If the directory is deleted
    /// before the first name is read, that item is an error of kind [`Other`](ErrorKind::Other).
    ///
    /// # Examples
    ///
    /// ```
    /// use kelson_fs::PrivateDir;
    /// # let root = tempfile::tempdir()?;
    /// # let path = root.path().join("state");
    /// # kelson_fs::create_private_dir(&path)?;
    ///
    /// const MAX_ENTRIES: usize = 1000;
    ///
    /// let dir = PrivateDir::open(&path)?;
    /// dir.write_private("token", "secret")?;
    ///
    /// let mut entries = Vec::new();
    /// for name in dir.names()? {
    ///     let name = name?;
    ///     if entries.len() == MAX_ENTRIES {
    ///         return Err("too many entries".into());
    ///     }
    ///
    ///     entries.push(name);
    /// }
    ///
    /// assert_eq!(entries, ["token"]);
    /// #
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn names(&self) -> io::Result<Names> {
        self.list_names(false)
    }

    /// Lists every name except `.` and `..`, including [reserved names](crate::is_reserved_name).
    ///
    /// A temporary entry may still be in use. Follow the locking rules for
    /// [leftover temporary files](Self#leftover-temporary-files) before removing it.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`names`](Self::names), including during iteration.
    pub fn names_with_leftovers(&self) -> io::Result<Names> {
        self.list_names(true)
    }

    fn list_names(&self, include_reserved: bool) -> io::Result<Names> {
        Ok(Names {
            entries: self.run_checked(|| self.directory.entries())?,
            include_reserved,
        })
    }

    /// Reads a private file of at most `max_bytes` bytes, as
    /// [`read_private`](crate::read_private) does.
    ///
    /// # Errors
    ///
    /// Returns [`NotFound`](ErrorKind::NotFound) for a missing file and
    /// [`FileTooLarge`](ErrorKind::FileTooLarge) with
    /// [`Refusal::SizeLimit`](crate::Refusal::SizeLimit) for one over the limit. Otherwise fails
    /// as `read_private` does.
    pub fn read_private(&self, name: impl AsRef<OsStr>, max_bytes: u64) -> io::Result<Vec<u8>> {
        self.read_private_snapshot(name, max_bytes)
            .map(|(_, bytes)| bytes)
    }

    /// Reads a private file of at most `max_bytes` bytes, or returns `None` if there is none, as
    /// [`read_private_if_exists`](crate::read_private_if_exists) does. A deleted directory is an
    /// error, not `None`.
    ///
    /// # Errors
    ///
    /// Fails as [`read_private`](Self::read_private) does, except for a missing file.
    pub fn read_private_if_exists(
        &self,
        name: impl AsRef<OsStr>,
        max_bytes: u64,
    ) -> io::Result<Option<Vec<u8>>> {
        none_if_missing(self.read_private(name, max_bytes))
    }

    /// Returns metadata and contents from the same open private file, as
    /// [`read_private_snapshot`](crate::read_private_snapshot) does.
    ///
    /// # Errors
    ///
    /// Fails as [`read_private`](Self::read_private) does.
    pub fn read_private_snapshot(
        &self,
        name: impl AsRef<OsStr>,
        max_bytes: u64,
    ) -> io::Result<(Metadata, Vec<u8>)> {
        let target = Target::new(&self.directory, name.as_ref())?;

        self.run_checked(|| read_at(&target, max_bytes))
    }

    /// Returns metadata and contents from the same open private file, or `None` if it is missing.
    ///
    /// # Errors
    ///
    /// Returns all errors of [`read_private_snapshot`](Self::read_private_snapshot) except
    /// [`ErrorKind::NotFound`]. A deleted directory still gives an error.
    pub fn read_private_snapshot_if_exists(
        &self,
        name: impl AsRef<OsStr>,
        max_bytes: u64,
    ) -> io::Result<Option<(Metadata, Vec<u8>)>> {
        none_if_missing(self.read_private_snapshot(name, max_bytes))
    }

    /// Creates or atomically replaces a private file, as
    /// [`write_private`](crate::write_private) does.
    ///
    /// # Errors
    ///
    /// Fails as `write_private` does. [`WriteError::AfterPublish`] means the new file is already
    /// visible.
    pub fn write_private(
        &self,
        name: impl AsRef<OsStr>,
        bytes: impl AsRef<[u8]>,
    ) -> Result<(), WriteError> {
        self.write_checked(name.as_ref(), |target| write_at(target, bytes.as_ref()))
    }

    /// Creates a private file only if the name is free, as
    /// [`create_private`](crate::create_private) does.
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::AlreadyExists`] if the name is taken. Otherwise fails as
    /// `create_private` does.
    pub fn create_private(
        &self,
        name: impl AsRef<OsStr>,
        bytes: impl AsRef<[u8]>,
    ) -> Result<(), WriteError> {
        self.write_checked(name.as_ref(), |target| create_at(target, bytes.as_ref()))
    }

    /// Opens a private file to append to it, creating an empty one if there is none, as
    /// [`open_private_append`](crate::open_private_append) does.
    ///
    /// # Errors
    ///
    /// Fails as `open_private_append` does.
    pub fn open_private_append(&self, name: impl AsRef<OsStr>) -> io::Result<File> {
        let target = Target::new(&self.directory, name.as_ref())?;

        self.run_checked(|| open_or_create_at(&target, Access::Append))
    }

    /// Gives the file or directory `from` the name `to`, only if `to` is free. Use it to publish a
    /// file that you wrote under another name, where [`write_private`](Self::write_private) would
    /// replace what has the name.
    ///
    /// A rename does not sync what a file holds. If you wrote to it through a handle, such as one
    /// from [`open_private_append`](Self::open_private_append), call [`File::sync_data`] first, or
    /// a crash can leave the new name without all of the contents.
    /// [`write_private`](Self::write_private) and [`create_private`](Self::create_private) sync
    /// what they write.
    ///
    /// Keep lock files in place. On Unix a held one moves like any file, and a new file under the
    /// old name can then be locked as well.
    ///
    /// If `to` is taken, also by a call that runs at the same time, nothing is renamed or replaced.
    /// `from` is not checked first, as with [`remove_file`](Self::remove_file), so you can move
    /// aside a file that the private file checks refuse. Every later read or lock of `to` checks
    /// it.
    ///
    /// Linux and macOS rename atomically and need a file system that can rename without replacing.
    /// Windows moves the entry, which fails for a file that is open without delete sharing, such as
    /// a held lock file, and for a directory that a `PrivateDir` holds. There, two calls that move
    /// one entry to two names at the same time can both succeed, and the entry then has only one of
    /// those names, so take a lock if a rename is how a caller claims a file.
    ///
    /// On Windows, file attributes can change during a move.
    /// Restoring them can fail even when the move succeeds or the destination is taken.
    ///
    /// On the case-insensitive file systems of macOS and Windows, a `to` that differs from `from`
    /// only in case renames the entry to that case.
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::AlreadyExists`] if `to` is taken, also by `from` itself.
    /// [`WriteError::BeforePublish`] means nothing was renamed: for example `from` is missing
    /// ([`NotFound`](ErrorKind::NotFound)), a name is not allowed, or the file system cannot rename
    /// without replacing ([`Unsupported`](ErrorKind::Unsupported)). [`WriteError::AfterPublish`]
    /// means the entry has the new name, but the directory could not be synced, so a crash can undo
    /// the rename. Windows does not guarantee that a rename survives a crash.
    ///
    /// # Examples
    ///
    /// ```
    /// use kelson_fs::{PrivateDir, WriteError};
    /// # let root = tempfile::tempdir()?;
    /// # let path = root.path().join("state");
    /// # kelson_fs::create_private_dir(&path)?;
    ///
    /// let dir = PrivateDir::open(&path)?;
    /// dir.write_private("record.next", "1")?;
    /// dir.rename_new("record.next", "record")?;
    ///
    /// dir.write_private("record.next", "2")?;
    /// let taken = dir.rename_new("record.next", "record");
    /// assert!(matches!(taken, Err(WriteError::AlreadyExists(_))));
    /// assert_eq!(dir.read_private("record", 1)?, b"1");
    /// #
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn rename_new(
        &self,
        from: impl AsRef<OsStr>,
        to: impl AsRef<OsStr>,
    ) -> Result<(), WriteError> {
        let from =
            Target::new(&self.directory, from.as_ref()).map_err(WriteError::BeforePublish)?;
        let to = Target::new(&self.directory, to.as_ref()).map_err(WriteError::BeforePublish)?;

        self.publish_checked(|| rename_new_at(&from, &to))
    }

    /// Creates a private directory in this one, as
    /// [`create_private_dir`](crate::create_private_dir) does. Open it with
    /// [`open_dir`](Self::open_dir).
    ///
    /// Like that function, this does not sync the directory it creates in. On Unix call
    /// [`sync_all`](Self::sync_all) to keep the new directory after a crash. Where the directory
    /// can be there already, use [`open_or_create_dir`](Self::open_or_create_dir), which also syncs
    /// and opens it.
    ///
    /// # Errors
    ///
    /// Returns [`AlreadyExists`](ErrorKind::AlreadyExists) if the name is taken. Otherwise fails as
    /// `create_private_dir` does, and the new directory may then remain as it describes.
    pub fn create_private_dir(&self, name: impl AsRef<OsStr>) -> io::Result<()> {
        let target = Target::new(&self.directory, name.as_ref())?;

        self.run_checked(|| target.directory.create_private_dir(target.name))
    }

    /// Opens a private directory in this one, without following a symlink or reparse point.
    ///
    /// The result is like one from [`open`](Self::open). It does not borrow this one, and on Unix
    /// it keeps working if either directory is moved.
    ///
    /// # Errors
    ///
    /// Returns [`NotFound`](ErrorKind::NotFound) if there is no entry of that name. Otherwise fails
    /// as `open` does, or if this directory does not pass the check.
    pub fn open_dir(&self, name: impl AsRef<OsStr>) -> io::Result<Self> {
        let target = Target::new(&self.directory, name.as_ref())?;

        self.run_checked(|| Self::checked(target.directory.open_held_child(target.name)?))
    }

    /// Opens a private directory in this one, creating it first if there is none.
    ///
    /// The result is like one from [`open_dir`](Self::open_dir). A directory that is already there
    /// is not changed. Before opening the directory, the call syncs its parent as
    /// [`sync_all`](Self::sync_all) does, also when it created nothing, because an earlier run can
    /// have created the directory and stopped before the sync.
    ///
    /// Concurrent calls have the same limitations as
    /// [`create_private_dir_all`](crate::create_private_dir_all).
    ///
    /// # Errors
    ///
    /// Fails as `open_dir` does if the name is taken by something that it refuses, such as a file,
    /// a link or a directory that is not private, and as
    /// [`create_private_dir`](Self::create_private_dir) does if the directory cannot be created.
    /// Also fails if the sync fails. A directory that is removed before it is opened is not created
    /// again, and the error of `open_dir` is returned.
    ///
    /// # Examples
    ///
    /// ```
    /// use kelson_fs::PrivateDir;
    /// # let root = tempfile::tempdir()?;
    /// # let path = root.path().join("state");
    /// # kelson_fs::create_private_dir(&path)?;
    ///
    /// let dir = PrivateDir::open(&path)?;
    /// // The first run creates `entries`, and a later one opens it.
    /// let entries = dir.open_or_create_dir("entries")?;
    /// entries.write_private("first", "1")?;
    /// #
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn open_or_create_dir(&self, name: impl AsRef<OsStr>) -> io::Result<Self> {
        self.open_or_create_dir_by(name.as_ref(), Directory::sync)
    }

    // Does the work of `open_or_create_dir`, using `sync` to flush this directory.
    fn open_or_create_dir_by(
        &self,
        name: &OsStr,
        sync: impl FnOnce(&Directory) -> io::Result<()>,
    ) -> io::Result<Self> {
        // A name that is taken, also by a call that ran meanwhile, is left to `open_dir` to judge.
        if let Err(error) = self.create_private_dir(name)
            && error.kind() != ErrorKind::AlreadyExists
        {
            return Err(error);
        }

        sync(&self.directory)?;

        self.open_dir(name)
    }

    /// Waits for a lock on a private file, creating an empty one if needed, as
    /// [`FileLock::acquire`] does. Keep the lock file in place.
    ///
    /// # Errors
    ///
    /// Fails as `FileLock::acquire` does.
    pub fn lock(&self, name: impl AsRef<OsStr>, mode: LockMode) -> io::Result<FileLock> {
        let target = Target::new(&self.directory, name.as_ref())?;

        self.run_checked(|| acquire_at(&target, mode))
            .map_err(|error| lock_failure(&self.directory, error))
    }

    /// Tries to lock a private file without waiting, as [`FileLock::try_acquire`] does.
    ///
    /// # Errors
    ///
    /// Returns [`TryLockError::WouldBlock`] if another holder blocks the lock, and
    /// [`TryLockError::Error`] for other failures.
    pub fn try_lock(
        &self,
        name: impl AsRef<OsStr>,
        mode: LockMode,
    ) -> Result<FileLock, TryLockError> {
        let target = Target::new(&self.directory, name.as_ref()).map_err(TryLockError::Error)?;

        self.run_checked(|| match try_acquire_at(&target, mode) {
            Err(TryLockError::Error(error)) => Err(error),
            outcome => Ok(outcome),
        })
        .unwrap_or_else(|error| Err(TryLockError::Error(lock_failure(&self.directory, error))))
    }

    /// Removes a file, as [`std::fs::remove_file`] does. On Unix a crash can bring the file back
    /// until [`sync_all`](Self::sync_all) succeeds. Windows does not guarantee that it stays
    /// removed, even after that.
    ///
    /// The file is not checked first. On Unix a symlink is removed and its target stays. On
    /// Windows a link to a file is removed the same way, but a directory link or a junction is
    /// refused.
    ///
    /// Do not remove a lock file, because a new file under the same name can be locked while the
    /// old one is still held. Reserved names are accepted too. To remove every [leftover temporary
    /// file](Self#leftover-temporary-files), call [`remove_leftovers`](Self::remove_leftovers).
    /// Where there may be no file, use [`remove_file_if_exists`](Self::remove_file_if_exists).
    ///
    /// # Errors
    ///
    /// Fails if the name is missing or is a directory, or on other I/O errors.
    pub fn remove_file(&self, name: impl AsRef<OsStr>) -> io::Result<()> {
        let target = Target::any_name(&self.directory, name.as_ref())?;

        self.run_checked(|| target.directory.remove(target.name))
    }

    /// Removes a file as [`remove_file`](Self::remove_file) does, if there is one, and returns
    /// whether it removed it. A deleted directory is an error, not `false`.
    ///
    /// This does not sync the directory. Where the removal must survive a crash, call
    /// [`sync_all`](Self::sync_all) also after `false`, because an earlier run can have removed the
    /// file and not synced the directory.
    ///
    /// # Errors
    ///
    /// Fails as `remove_file` does, except for a missing file.
    pub fn remove_file_if_exists(&self, name: impl AsRef<OsStr>) -> io::Result<bool> {
        none_if_missing(self.remove_file(name)).map(|removed| removed.is_some())
    }

    /// Removes the [leftover temporary files](Self#leftover-temporary-files): every entry with a
    /// [reserved name](crate::is_reserved_name). A file is removed, and a directory only if it is
    /// empty. One that holds something stays, and that is not an error. A link is removed itself
    /// and its target stays. Other names are not touched. If the call removed something, it then
    /// syncs the directory as [`sync_all`](Self::sync_all) does.
    ///
    /// `lock` shows that you hold a lock. The call does not check that it is exclusive or that it
    /// is the one the writers take. [Leftover temporary files](Self#leftover-temporary-files) says
    /// which lock you need. The crate never calls this on its own.
    ///
    /// # Errors
    ///
    /// If [`names_with_leftovers`](Self::names_with_leftovers) fails, the call removes nothing.
    /// If an entry cannot be removed, the call goes on with the others
    /// and returns the first error. An entry that is gone meanwhile is not an error. A failure to
    /// sync the directory is returned if there was no earlier one.
    ///
    /// A leftover that stays does not stop reads, writes or locks, so you can report the error and
    /// go on.
    ///
    /// # Examples
    ///
    /// ```
    /// use kelson_fs::{LockMode, PrivateDir};
    /// # let root = tempfile::tempdir()?;
    /// # let path = root.path().join("state");
    /// # kelson_fs::create_private_dir(&path)?;
    ///
    /// let dir = PrivateDir::open(&path)?;
    /// // Once, before any writers start, create the lock file and leave it in place.
    /// drop(dir.lock("app.lock", LockMode::Exclusive)?);
    ///
    /// # std::fs::write(path.join("~LEFT.KFS"), "part of a write")?;
    /// // During normal operation, take the same lock as every writer in this directory.
    /// let guard = dir.lock("app.lock", LockMode::Exclusive)?;
    /// dir.remove_leftovers(&guard)?;
    /// # assert!(!path.join("~LEFT.KFS").exists());
    /// #
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn remove_leftovers(&self, lock: &FileLock) -> io::Result<()> {
        // The argument is there so that a caller has to hold a lock.
        let _ = lock;

        self.remove_leftovers_by(|name| self.directory.remove_entry(name), Directory::sync)
    }

    // Does the work of `remove_leftovers`, using `remove` for each entry and `sync` to flush the
    // directory.
    fn remove_leftovers_by(
        &self,
        mut remove: impl FnMut(&OsStr) -> io::Result<()>,
        sync: impl FnOnce(&Directory) -> io::Result<()>,
    ) -> io::Result<()> {
        // All names are read before the first removal. So a failed listing removes nothing, and no
        // removal changes a listing that is under way.
        let mut leftovers = Vec::new();
        for name in self.names_with_leftovers()? {
            let name = name?;
            if is_reserved_name(&name) {
                leftovers.push(name);
            }
        }

        let mut removed = false;
        let mut outcome = Ok(());
        for name in leftovers {
            match self.run_checked(|| remove(&name)) {
                Ok(()) => removed = true,
                // Someone else removed it meanwhile.
                Err(error) if error.kind() == ErrorKind::NotFound => {},
                // A directory that holds something stays.
                Err(error) if error.kind() == ErrorKind::DirectoryNotEmpty => {},
                Err(error) => outcome = outcome.and(Err(error)),
            }
        }

        if removed {
            let synced = sync(&self.directory);
            outcome = outcome.and(synced);
        }

        outcome
    }

    /// Flushes the names in the directory to disk. Writes, renames and
    /// [`open_or_create_dir`](Self::open_or_create_dir) already do this, so call it after removing
    /// files or after [`create_private_dir`](Self::create_private_dir). Unlike the other methods,
    /// it does not check the directory. On Windows it does nothing, because Windows does not
    /// guarantee directory durability.
    ///
    /// # Errors
    ///
    /// Returns the operating system error if the flush fails.
    pub fn sync_all(&self) -> io::Result<()> {
        self.directory.sync()
    }

    fn checked(directory: Directory) -> io::Result<Self> {
        directory.check_held_by_listing()?;

        Ok(Self { directory })
    }

    // Runs `work` after checking the directory. That check cannot see a later deletion, or one that
    // overlayfs hides. A lookup in a deleted directory ends in `NotFound`, so a `NotFound` stands
    // only if the directory also passes the check that reads it.
    fn run_checked<T>(&self, work: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        self.directory.check_held()?;

        work().map_err(|error| {
            if error.kind() != ErrorKind::NotFound {
                return error;
            }

            self.directory
                .check_held_by_listing()
                .err()
                .unwrap_or(error)
        })
    }

    // Runs a write of `name` through `publish_checked`.
    fn write_checked(
        &self,
        name: &OsStr,
        write: impl FnOnce(&Target<'_>) -> Result<(), WriteError>,
    ) -> Result<(), WriteError> {
        let target = Target::new(&self.directory, name).map_err(WriteError::BeforePublish)?;

        self.publish_checked(|| write(&target))
    }

    // Runs a publication through `run_checked`. Only a failure before publication can come from a
    // deleted directory, so only that one is checked again.
    fn publish_checked(
        &self,
        publish: impl FnOnce() -> Result<(), WriteError>,
    ) -> Result<(), WriteError> {
        self.run_checked(|| match publish() {
            Err(WriteError::BeforePublish(error)) => Err(error),
            outcome => Ok(outcome),
        })
        .unwrap_or_else(|error| Err(WriteError::BeforePublish(error)))
    }
}

/// Lends the directory to calls that take a descriptor, such as `unlinkat`, for work this type does
/// not offer. To list it, use [`PrivateDir::names`].
///
/// Available on Unix only.
///
/// A duplicate of the descriptor shares its read position with the original, so reading the entries
/// through duplicates a second time finds nothing.
///
/// ```
/// use kelson_fs::PrivateDir;
/// use rustix::fs::{AtFlags, unlinkat};
/// # let root = tempfile::tempdir()?;
/// # let path = root.path().join("state");
/// # kelson_fs::create_private_dir(&path)?;
///
/// let dir = PrivateDir::open(&path)?;
/// dir.create_private_dir("unused")?;
///
/// // `PrivateDir` has no method that removes a directory of yours.
/// unlinkat(&dir, "unused", AtFlags::REMOVEDIR)?;
/// dir.sync_all()?;
/// assert_eq!(dir.names_with_leftovers()?.count(), 0);
/// #
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[cfg(unix)]
impl AsFd for PrivateDir {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.directory.as_fd()
    }
}

/// Holds a directory that the caller opened, for example a subdirectory opened with `openat`. The
/// directory is opened again through `fd`, so it needs read and search permission, and `fd` is
/// closed. It is checked as [`PrivateDir::open`] checks a path.
///
/// Available on Unix only.
#[cfg(unix)]
impl TryFrom<OwnedFd> for PrivateDir {
    type Error = io::Error;

    fn try_from(fd: OwnedFd) -> io::Result<Self> {
        Self::checked(Directory::reopen(fd.as_fd())?)
    }
}

/// The names returned by [`PrivateDir::names`] or [`PrivateDir::names_with_leftovers`].
#[derive(Debug)]
pub struct Names {
    entries: Entries,
    include_reserved: bool,
}

impl Iterator for Names {
    type Item = io::Result<OsString>;

    fn next(&mut self) -> Option<Self::Item> {
        self.entries.find(|entry| {
            self.include_reserved || !matches!(entry, Ok(name) if is_reserved_name(name))
        })
    }
}

#[cfg(test)]
mod tests;
