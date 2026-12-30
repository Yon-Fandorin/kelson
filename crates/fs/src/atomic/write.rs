//! Publishes files and retries document writes after a competing creation.

use std::{
    io::{self, ErrorKind},
    path::Path,
};

use super::{
    error::WriteError,
    staged::{Publication, stage},
};
use crate::platform::{Directory, Target};

/// Creates or atomically replaces a private file.
///
/// On Unix, replacement resets the mode to `0600`, even for a read-only private file.
/// On macOS the new file takes no ACL entry from the old one.
/// Use [`replace_existing`] to keep the original permissions.
///
/// # Errors
///
/// Fails on I/O errors or if an existing file fails the private file checks, and on macOS if
/// the new file inherits a denial of deletion. The crate documentation describes what else a
/// macOS ACL can stop, and what a write then leaves behind.
/// [`WriteError::AfterPublish`] means the new file is already visible.
pub fn write_private(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> Result<(), WriteError> {
    write(path.as_ref(), bytes.as_ref(), Publication::Private)
}

/// Creates a private file only if the destination is absent.
///
/// The file is written under a temporary name and then renamed to the destination without
/// replacing it, so it never has a second name. On a Unix file system that cannot rename without
/// replacing, it is published by a hard link instead and the temporary name is removed.
///
/// # Errors
///
/// Returns [`WriteError::AlreadyExists`] for a destination conflict. Other errors include
/// denied permissions, failures after publication, and a Unix file system that can neither rename
/// without replacing nor make hard links. A directory that passes a denial of deletion on to new
/// files on macOS gives [`WriteError::BeforePublish`], also when the destination exists.
pub fn create_private(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> Result<(), WriteError> {
    write(path.as_ref(), bytes.as_ref(), Publication::Create)
}

/// Creates or atomically replaces a regular file.
///
/// For an existing file, this preserves access permissions as [`replace_existing`] does.
/// For a new file, Unix requests mode `0666` subject to the umask or the directory's
/// default ACL. On Windows the process user owns the file, even when running as
/// administrator. The file inherits its DACL from the parent directory.
/// These permissions apply to the temporary file too.
/// Use [`write_private`] for private data.
///
/// The file and its immediate parent must not be symlinks or Windows reparse points.
/// If another writer creates the file first, this call tries once to replace that
/// file, keeping its permissions. If a file disappears after it was opened, the
/// replacement can recreate it with the original permissions. Hold a separate
/// lock if writers must not overwrite each other's changes.
///
/// # Errors
///
/// Fails on I/O errors or if the file fails the checks of [`replace_existing`].
/// If the competing writer's file disappears before the retry opens it, returns
/// [`WriteError::BeforePublish`] with [`ErrorKind::NotFound`].
/// On macOS, if another writer replaces the file while this call checks its ACL, returns
/// [`WriteError::BeforePublish`] with [`Refusal::Changed`](crate::Refusal::Changed).
/// Try again in that case.
/// [`WriteError::AfterPublish`] means the new contents are already visible.
///
/// # Examples
///
/// ```
/// # let dir = tempfile::tempdir()?;
/// let path = dir.path().join("report.csv");
/// kelson_fs::write_file(&path, "count\n42\n")?;
/// assert_eq!(std::fs::read(path)?, b"count\n42\n");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn write_file(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> Result<(), WriteError> {
    let target = Target::open(path.as_ref()).map_err(WriteError::BeforePublish)?;
    let bytes = bytes.as_ref();

    write_document(|mode| publish(&target, bytes, mode, Directory::sync))
}

/// Replaces an existing regular document, preserving its access permissions.
///
/// On Unix this preserves the permission bits and requires matching owner and group. The new
/// file keeps the sticky bit and gets neither the setuid nor the setgid bit, which a write to
/// the document itself would usually clear. On Linux and macOS the document's access ACL
/// replaces any entries the temporary file inherited. macOS skips permissions its tools
/// cannot name, such as generic rights, even in deny entries.
/// On Windows the document must belong to the process user. Its DACL must match
/// either the one a new file inherits in that directory or the private DACL used
/// by [`write_private`].
/// Other file attributes are not copied.
/// Serialize changes to the destination with a separate lock throughout the operation.
///
/// # Errors
///
/// Fails on a missing or unreadable source, unsupported permissions or I/O errors.
/// [`WriteError::AfterPublish`] means replacement already succeeded.
pub fn replace_existing(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> Result<(), WriteError> {
    write(path.as_ref(), bytes.as_ref(), Publication::Preserve)
}

// Creates the file with `bytes` at a `Target` that is already open, only if its name is free.
// Empty `bytes` make a new lock file or file to append to.
pub fn create_at(target: &Target<'_>, bytes: &[u8]) -> Result<(), WriteError> {
    publish(target, bytes, Publication::Create, Directory::sync)
}

// Creates or replaces a private file at a `Target` that is already open.
pub fn write_at(target: &Target<'_>, bytes: &[u8]) -> Result<(), WriteError> {
    publish(target, bytes, Publication::Private, Directory::sync)
}

// Renames the entry at `from` to the name of `to`, which must be free, in the directory of both.
pub fn rename_new_at(from: &Target<'_>, to: &Target<'_>) -> Result<(), WriteError> {
    rename_new(from, to, Directory::sync)
}

fn write(path: &Path, bytes: &[u8], publication: Publication) -> Result<(), WriteError> {
    let target = Target::open(path).map_err(WriteError::BeforePublish)?;

    publish(&target, bytes, publication, Directory::sync)
}

fn write_document(
    mut attempt: impl FnMut(Publication) -> Result<(), WriteError>,
) -> Result<(), WriteError> {
    match attempt(Publication::Preserve) {
        Err(WriteError::BeforePublish(error)) if error.kind() == ErrorKind::NotFound => {},
        result => return result,
    }

    match attempt(Publication::CreateDocument) {
        // Reopen the winner to check its permissions before replacing it.
        Err(WriteError::AlreadyExists(_)) => attempt(Publication::Preserve),
        result => result,
    }
}

fn publish(
    target: &Target<'_>,
    bytes: &[u8],
    publication: Publication,
    sync: impl FnOnce(&Directory) -> io::Result<()>,
) -> Result<(), WriteError> {
    let staged = stage(target, bytes, &publication).map_err(WriteError::BeforePublish)?;
    let directory = &target.directory;
    let linked = match publication {
        Publication::Private | Publication::Preserve => {
            directory
                .replace(&staged.name, target.name)
                .map_err(WriteError::BeforePublish)?;

            false
        },
        Publication::Create | Publication::CreateDocument => directory
            .install_new(&staged.name, target.name)
            .map_err(unpublished)?,
    };

    staged.finish(linked, sync)
}

fn rename_new(
    from: &Target<'_>,
    to: &Target<'_>,
    sync: impl FnOnce(&Directory) -> io::Result<()>,
) -> Result<(), WriteError> {
    from.directory
        .rename_new(from.name, to.name)
        .map_err(unpublished)?;

    sync(&from.directory).map_err(WriteError::AfterPublish)
}

// Returns the error of a publication that replaces nothing and did not happen.
fn unpublished(error: io::Error) -> WriteError {
    if error.kind() == ErrorKind::AlreadyExists {
        WriteError::AlreadyExists(error)
    } else {
        WriteError::BeforePublish(error)
    }
}

#[cfg(test)]
mod tests;
