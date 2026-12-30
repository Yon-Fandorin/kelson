//! Atomic writes, bounded reads, and file locks for Linux, macOS, and Windows.
//!
//! | Task | Function |
//! | --- | --- |
//! | Create private state without overwriting a file | [`create_private`] |
//! | Save private state, creating or replacing the file | [`write_private`] |
//! | Save a document with default permissions if new, or keep existing permissions | [`write_file`] |
//! | Replace a document, keeping its permissions, and fail if it is missing | [`replace_existing`] |
//! | Copy permission bits on Unix, and the access ACL on Linux and macOS | `copy_permissions` |
//! | Do the same with different permission bits | `copy_permissions_with_mode` |
//! | Set permission bits and clear the access ACL on Linux and macOS | `set_exact_permissions` |
//! | Append to a private file, such as a log | [`open_private_append`] |
//! | Read a regular file up to a byte limit, following links | [`read_file`] or [`read_file_if_exists`] |
//! | Read from the current position of an open file up to a byte limit | [`read_open_file`] |
//! | Read private state up to a byte limit | [`read_private`] or [`read_private_snapshot`] |
//! | Read private state that may not be there yet | [`read_private_if_exists`] or [`read_private_snapshot_if_exists`] |
//! | Compare an open file before and after an operation | [`FileStamp`] |
//! | Open a directory without following any symlinks on Unix | `open_dir_nofollow` or `open_dir_nofollow_at` |
//! | Check a file without reading its contents | [`private_metadata`] |
//! | Prepare a directory for private sidecars | [`create_private_dir_all`] or [`check_private_dir`] |
//! | Create one private directory that must be new | [`create_private_dir`] |
//! | Check a sidecar created by another library | [`private_sidecar_metadata`] |
//! | Coordinate processes through a lock file | [`FileLock`] |
//! | Tell why a check refused something | [`refusal`](crate::refusal()) |
//! | Keep several calls in the same directory | [`PrivateDir`] |
//!
//! # Updating shared state
//!
//! Use a separate, persistent lock file. Replacing the data file leaves any lock on
//! the old file. All writers must use the same lock and hold it through the update.
//! With atomic replacement, a successful [`read_private`] returns one whole version
//! without a lock. Frequent replacements can exhaust the [retries](read_private_snapshot).
//! For in-place changes such as [appends](open_private_append#reading-while-appending),
//! take the writers' lock in [shared mode](LockMode::Shared) while reading.
//! On some Unix file systems [`private_metadata`] and
//! [`private_sidecar_metadata`] can fail while a file is being created, as
//! [Filesystem requirements](#filesystem-requirements) describes.
//!
//! ```
//! use std::{error::Error, io, path::Path};
//! use kelson_fs::{
//!     FileLock, LockMode, WriteError, create_private, read_private_if_exists, write_private,
//! };
//!
//! /// The decimal representation of `u64::MAX` occupies 20 bytes.
//! const COUNTER_BYTES: u64 = 20;
//!
//! enum Recorded {
//!     Complete,
//!     PublishedWithWarning(io::Error),
//! }
//!
//! fn record_start(dir: &Path) -> Result<Recorded, Box<dyn Error>> {
//!     let _guard = FileLock::acquire(dir.join("starts.lock"), LockMode::Exclusive)?;
//!     let path = dir.join("starts");
//!     let result = match read_private_if_exists(&path, COUNTER_BYTES)? {
//!         Some(bytes) => {
//!             let starts = std::str::from_utf8(&bytes)?.parse::<u64>()?;
//!             let next = starts.checked_add(1).ok_or("start counter overflow")?;
//!
//!             write_private(&path, next.to_string().as_bytes())
//!         }
//!         None => create_private(&path, b"1"),
//!     };
//!
//!     match result {
//!         Ok(()) => Ok(Recorded::Complete),
//!         Err(WriteError::AfterPublish(error)) => Ok(Recorded::PublishedWithWarning(error)),
//!         Err(error) => Err(error.into()),
//!     }
//! }
//! #
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let dir = tempfile::tempdir()?;
//! # for _ in 0..2 {
//! #     if let Recorded::PublishedWithWarning(error) = record_start(dir.path())? {
//! #         return Err(error.into());
//! #     }
//! # }
//! #
//! # assert_eq!(kelson_fs::read_private(dir.path().join("starts"), COUNTER_BYTES)?, b"2");
//! #
//! # Ok(())
//! # }
//! ```
//!
//! [`create_private`] prevents initialization from overwriting an existing counter.
//! [`WriteError::AfterPublish`] means the counter has already advanced. Report the
//! cleanup or sync failure to the caller. Retrying the increment would count the
//! same start twice.
//!
//! # Private files
//!
//! On Unix, new private files use mode `0600`. An existing file must belong to the
//! effective user and have no group or other permission bits. For example, `0400` and
//! `4600` pass the privacy check and `0640` fails. Windows requires the current
//! process user to own the file and a protected discretionary ACL (DACL) granting
//! only that user full access.
//!
//! # macOS access control lists
//!
//! Privacy checks skip the access control list (ACL) of an existing file or directory, so an entry
//! that allows access lets its account in, whatever the permission bits say. A new private file
//! or directory loses the entries that allow access which its directory passes on, before
//! anything is written to it, and keeps those that only deny access.
//!
//! A removed entry is there for an instant first, and an account that it names can use that
//! instant:
//!
//! - If it opens a new file then, it keeps that access through its handle, also to what is written
//!   later. The temporary file of a write is a new file, so an account that may not read a document
//!   can still read the new contents that [`replace_existing`] or [`write_file`] writes.
//! - If the entry lets it add to a directory, it can put something into a new one.
//!   [`create_private_dir`] and [`PrivateDir::create_private_dir`] then fail and leave that
//!   directory. They cannot tell if the entry also let the account change the ACL and it removed
//!   its own entry first.
//!
//! Where that matters, pass no allow entry on in the directory.
//!
//! A write fails if the new private file inherits a denial of `delete`, because the system
//! could refuse to rename it or to remove its temporary name. Other denials apply to a new file
//! as macOS defines them, and a write is not refused ahead for what macOS may deny:
//!
//! - A file whose own entry denies `delete` to the process user can be read, but [`write_private`],
//!   [`write_file`] and [`replace_existing`] cannot replace it.
//! - Where a directory denies `delete_child` to the process user, [`write_private`],
//!   [`write_file`], [`replace_existing`] and [`create_private`] fail after writing a temporary
//!   file, which stays with the new contents. So does every call that would create a lock file or a
//!   file to append to.
//! - A denial of `delete` that new files inherit together with a denial of reading their attributes
//!   or ACL leaves an empty temporary file behind.
//!
//! An owner, permission bits, a DACL, or a macOS ACL that this crate refuses gives
//! [`ErrorKind::PermissionDenied`](std::io::ErrorKind::PermissionDenied) with a message that
//! says what is wrong and what to do, without a path or a user name. Such an error
//! has no [`raw_os_error`](std::io::Error::raw_os_error), unlike a denial by the system. The
//! wording can change, so do not parse it: [`refusal`](crate::refusal()) returns the reason as a
//! [`Refusal`], for these and the other checks of this crate.
//!
//! Before you run a command that such a message names:
//!
//! - On macOS, `ls -lde` numbers the ACL entries of a directory. The numbers change when `chmod
//!   -a#` removes an entry, so list the entries again before the next removal.
//! - On Windows, `icacls` lists the entries of a path. `/remove:g` takes away what an account was
//!   granted, and `/remove:d` what it was denied. Remove the grants of all other accounts before a
//!   denial, which can be all that keeps a member of a granted group out. If an entry denies the
//!   process user, remove it with `/remove:d <user>`. PowerShell needs quotes around an argument
//!   that has parentheses.
//! - A document that others read can gain readers by `chgrp` or `icacls /reset`. Check who they are
//!   first. A new file in the directory of a document takes the group of the directory on macOS and
//!   in a set-group-ID directory, and otherwise the group of the process.
//!
//! # Filesystem requirements
//!
//! Use an existing directory you control on a local filesystem with atomic rename
//! and file locking. Writes, private reads, appends, and locks by path, including shared locks,
//! require permission to list the parent directory. [`create_private_dir`] also
//! requires that permission, and so does [`create_private_dir_all`] in each directory where it
//! creates one. [`check_private_dir`] and [`PrivateDir::open`] open the
//! target directory itself and require permission to list it.
//!
//! [`read_file`] and [`read_file_if_exists`] open the path directly and follow links.
//! For other file operations by path, keep the file and its immediate parent free of
//! symlinks and Windows reparse points. [`create_private_dir_all`] follows a symlink or
//! junction to a directory as `std` does.
//!
//! Operations that open the parent directory do so again on every call. Keep the ancestors
//! stable during a call and between calls that belong together, or use [`PrivateDir`],
//! which opens the directory once. Network shares are unsupported.
//! Use backslashes in verbatim Windows paths. Exclusive creation, including the first
//! creation of a lock file or of a file to append to, renames a temporary file without replacing
//! one. A Unix file system that cannot do that needs hard links for it.
//!
//! File names starting with `~` and ending in `.KFS` (ASCII case-insensitive)
//! are reserved for temporary files. Except for [`read_file`] and [`read_file_if_exists`],
//! calls that open, create, or lock a file by path, [`create_private_dir`], and
//! [`create_private_dir_all`] reject these names with
//! [`InvalidInput`](std::io::ErrorKind::InvalidInput), wrapped in
//! [`WriteError::BeforePublish`] for writes. Leave these files and their filesystem
//! aliases untouched, including when using other APIs, except to clear leftovers with
//! [`PrivateDir::remove_leftovers`].
//! [`PrivateDir::names`] skips these names. [`PrivateDir::names_with_leftovers`] includes them.
//!
//! Writers flush the new file before publication. If a write fails before publication,
//! cleanup can also fail and leave a temporary file in the directory. After an
//! [`AfterPublish`](WriteError::AfterPublish) error the new name may not survive a
//! crash. Windows does not guarantee directory durability after a crash.
//!
//! A Unix file system that cannot rename without replacing publishes a new file by a hard link
//! and then removes the temporary name. Until then the file has a second link, and
//! [`private_metadata`] and [`private_sidecar_metadata`] reject it with
//! [`InvalidInput`](std::io::ErrorKind::InvalidInput). Try again, because the call that creates the
//! file removes that name before it returns. Unless another program linked the file, an error that
//! stays means that the removal failed or the process died first, and that the temporary name is
//! left over. The parent directory is synced also when the removal fails. Clear the temporary name
//! with [`PrivateDir::remove_leftovers`], or, if another crate owns the directory, follow the
//! recovery procedure of that crate.

// Run the package README examples.
#![cfg_attr(doctest, doc = include_str!("../README.md"))]

mod atomic;
mod dir;
mod lock;
mod missing;
mod platform;
mod private;
mod read;
mod refusal;

#[cfg(unix)]
pub use self::platform::{
    copy_permissions, copy_permissions_with_mode, open_dir_nofollow, open_dir_nofollow_at,
    set_exact_permissions,
};
pub use self::{
    atomic::{WriteError, create_private, replace_existing, write_file, write_private},
    dir::{Names, PrivateDir},
    lock::{FileLock, LockMode},
    platform::{FileStamp, is_reserved_name},
    private::{
        check_private_dir, create_private_dir, create_private_dir_all, open_private_append,
        private_metadata, private_sidecar_metadata, read_private, read_private_if_exists,
        read_private_snapshot, read_private_snapshot_if_exists,
    },
    read::{read_file, read_file_if_exists, read_open_file},
    refusal::{Refusal, refusal},
};
