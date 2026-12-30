use std::{
    fs::File,
    io::{self, ErrorKind},
    path::Path,
};

use crate::{
    WriteError,
    atomic::create_at,
    platform::{Access, Target},
    refusal::{Refusal, refused_as},
};

/// Opens a private file to append to it, creating an empty one if there is none.
///
/// What the file holds stays, and every write goes to the end of the file as it is at that time,
/// also after a seek. The handle can also read the file and lock it. A new file is private like one
/// from [`create_private`](crate::create_private). An existing file must pass the private file
/// checks. Callers that create the file at the same time all open the same one.
///
/// What you write is not synced: call [`File::sync_data`] when it must survive a crash. Only the
/// call that creates the file syncs its name. If an earlier call failed or its process died, or
/// several processes can create the file without a lock, also call
/// [`PrivateDir::sync_all`](crate::PrivateDir::sync_all) on its directory. When you cannot tell,
/// call it once after opening the file.
///
/// # Several writers
///
/// Writes through several handles do not overwrite each other. A `write_all` can still take more
/// than one write, and the data of another writer can land between them. Where records must stay
/// whole, every writer holds a [`FileLock`](crate::FileLock) on a separate file around each record.
///
/// # Reading while appending
///
/// A [`read_private`](crate::read_private) that overlaps a write can return part of a record or
/// fail with [`InvalidData`](ErrorKind::InvalidData).
/// Read under the writers' lock, held as [`LockMode::Shared`](crate::LockMode::Shared). A single
/// writer then takes that lock too.
///
/// # Cutting off a failed record
///
/// To undo a write that failed part way, read the length before you write and pass it to
/// [`File::set_len`]. Hold the writers' lock from before you read the length, because `set_len`
/// also cuts off what others appended since.
///
/// On Windows `set_len` fails on this handle, because it may only append. Call it on a second
/// handle that you open with `File::options().write(true)`, under the same lock.
///
/// # Rotation
///
/// An open handle stays with its file when the file is renamed, so it goes on appending to the
/// renamed file. Rotate under the writers' lock, and open the file again for each record or after
/// each rotation.
///
/// # Errors
///
/// Fails if the file cannot be opened or created, or fails the private file checks. A symlink, a
/// reparse point, anything but a regular file and a reserved name are refused. If a new file cannot
/// be synced to the directory, this fails and the file stays. If another
/// process removes or renames the file before this call has opened it, this gives
/// [`Other`](ErrorKind::Other) with [`Refusal::Changed`](crate::Refusal::Changed), unless another
/// file that passes the checks has the name by then.
///
/// # Examples
///
/// ```
/// use std::io::Write;
///
/// use kelson_fs::{FileLock, LockMode, open_private_append, read_private};
/// # let root = tempfile::tempdir()?;
/// # let dir = root.path().join("logs");
/// # kelson_fs::create_private_dir(&dir)?;
///
/// for record in ["first\n", "second\n"] {
///     let _guard = FileLock::acquire(dir.join("events.lock"), LockMode::Exclusive)?;
///     let mut log = open_private_append(dir.join("events"))?;
///     log.write_all(record.as_bytes())?;
/// }
///
/// assert_eq!(read_private(dir.join("events"), 1024)?, b"first\nsecond\n");
/// #
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn open_private_append(path: impl AsRef<Path>) -> io::Result<File> {
    open_or_create_at(&Target::open(path.as_ref())?, Access::Append)
}

// Opens the private file at a `Target` with `access`, creating an empty one if there is none.
pub fn open_or_create_at(target: &Target<'_>, access: Access) -> io::Result<File> {
    // Publish only after the private permissions have been applied, even under contention.
    open_or_create_by(target, access, |target| create_at(target, &[]))
}

// Does the work of `open_or_create_at`, using `create` to publish the empty file.
fn open_or_create_by(
    target: &Target<'_>,
    access: Access,
    create: impl FnOnce(&Target<'_>) -> Result<(), WriteError>,
) -> io::Result<File> {
    if let Some(opened) = target.open_private_if_exists(access)? {
        return Ok(opened.file);
    }

    match create(target) {
        Ok(()) | Err(WriteError::AlreadyExists(_)) => {},
        // The holder of an exclusive lock on the file may remove leftover temporary files, and can
        // take the one of this call before the file gets its name. The file is there then, so open
        // it. Where it is not, the failure of the creation stands.
        Err(WriteError::BeforePublish(error)) => {
            let found = target.open_private_if_exists(access)?;

            return found.map(|opened| opened.file).ok_or(error);
        },
        // A name that was not synced can be gone after a crash.
        Err(WriteError::AfterPublish(error)) => return Err(error),
    }

    // The file was there, so `NotFound` now means that someone removed it.
    let opened = target.open_private(access).map_err(|error| {
        if error.kind() != ErrorKind::NotFound {
            return error;
        }

        refused_as(
            ErrorKind::Other,
            Refusal::Changed,
            "the file was removed while it was opened",
        )
    })?;

    Ok(opened.file)
}

#[cfg(test)]
mod tests;
