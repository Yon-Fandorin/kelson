use std::{
    fs::{File, Metadata},
    io::{self, ErrorKind},
    path::Path,
};

use crate::{
    missing::none_if_missing,
    platform::{Access, OpenedFile, Target, unchanged},
    read::read_bounded,
    refusal::{Refusal, refused_as},
};

/// Returns metadata from a private file's validated handle without reading its contents.
///
/// A replacement during the call is handled as [`read_private_snapshot`] describes. Keep the
/// path stable if another library will reopen the file by name. On a Unix file system that cannot
/// rename without replacing, a call during [`create_private`](crate::create_private) can find the
/// temporary name as a second link and report [`InvalidInput`](ErrorKind::InvalidInput). Try it
/// again.
///
/// # Errors
///
/// Fails if opening or validating the private file fails or it has multiple hard links.
pub fn private_metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    let target = Target::open(path.as_ref())?;

    target.with_private(Access::Read, OpenedFile::single_link_metadata)
}

/// Returns the metadata of a sidecar, a file that another library keeps in a private directory,
/// after checking the directory as [`check_private_dir`](crate::check_private_dir) does and then
/// the file.
///
/// Windows also accepts an inherited DACL granting only the process user full access, and
/// the Administrators group or SYSTEM as owner besides the process user. For example,
/// files that an elevated administrator creates can belong to the Administrators group.
///
/// # Errors
///
/// Fails on a directory check error or the same conditions as [`private_metadata`],
/// subject to the Windows rules above.
pub fn private_sidecar_metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    Target::open(path.as_ref())?.sidecar_metadata()
}

/// Reads a private file of at most `max_bytes` bytes.
///
/// An empty file returns an empty vector. A missing file returns [`ErrorKind::NotFound`], which
/// [`read_private_if_exists`] turns into `None`. A file over the limit returns
/// [`ErrorKind::FileTooLarge`] with [`Refusal::SizeLimit`], without returning partial data.
///
/// # Errors
///
/// Returns the same errors as [`read_private_snapshot`].
pub fn read_private(path: impl AsRef<Path>, max_bytes: u64) -> io::Result<Vec<u8>> {
    read_private_snapshot(path, max_bytes).map(|(_, bytes)| bytes)
}

/// Reads a private file of at most `max_bytes` bytes, or returns `None` if there is none.
///
/// This is [`read_private`] with `None` in place of its [`ErrorKind::NotFound`]: for a missing
/// file, for a missing parent directory, and for a file that is removed during the call, unless its
/// old contents are returned. A file that is there and fails a check is still an error. On Windows
/// a call that overlaps a removal can also fail with
/// [`PermissionDenied`](ErrorKind::PermissionDenied).
///
/// # Errors
///
/// Returns the other errors of [`read_private`].
///
/// # Examples
///
/// ```
/// use kelson_fs::{read_private_if_exists, write_private};
/// # let root = tempfile::tempdir()?;
/// # let path = root.path().join("token");
///
/// assert_eq!(read_private_if_exists(&path, 1024)?, None);
/// write_private(&path, b"secret")?;
/// assert_eq!(read_private_if_exists(&path, 1024)?.as_deref(), Some(&b"secret"[..]));
/// #
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn read_private_if_exists(
    path: impl AsRef<Path>,
    max_bytes: u64,
) -> io::Result<Option<Vec<u8>>> {
    none_if_missing(read_private(path, max_bytes))
}

/// Returns metadata and contents from the same open private file.
///
/// With atomic replacement by [`write_private`](crate::write_private), a successful read returns
/// one whole version without a lock. If the name moves to another file and a
/// check or the read of the old one then fails, the call opens the new file and checks it from the
/// start. On Unix it also starts over if the file gained or lost a hard link meanwhile, or if only
/// its change time moved, as when [`create_private`](crate::create_private) gives a new file its
/// name or when an ACL or an extended attribute is set. After 64 attempts it reports
/// the failure of the last one, which can happen when a large file is replaced faster than it can
/// be read. If the file is removed during the call, it returns the old contents or
/// [`ErrorKind::NotFound`], and on Windows it can also fail with [`ErrorKind::PermissionDenied`].
///
/// Any other change during the read, of the length, the modification time, or the Unix owner, group
/// or permission bits, is [`ErrorKind::InvalidData`]. Windows file attributes are not compared,
/// because [`PrivateDir::rename_new`](crate::PrivateDir::rename_new) changes them for a moment. Use
/// a shared lock with cooperating writers if the file can change in place.
///
/// # Errors
///
/// Returns [`ErrorKind::FileTooLarge`] with [`Refusal::SizeLimit`] if the file exceeds the limit,
/// and [`ErrorKind::InvalidData`] on a detected change. Also fails if opening, validating, or
/// reading the private file fails.
pub fn read_private_snapshot(
    path: impl AsRef<Path>,
    max_bytes: u64,
) -> io::Result<(Metadata, Vec<u8>)> {
    read_at(&Target::open(path.as_ref())?, max_bytes)
}

/// Returns metadata and contents from the same open private file, or `None` on
/// [`ErrorKind::NotFound`]. A missing parent also gives `None`, as in [`read_private_if_exists`].
///
/// # Errors
///
/// Returns all other errors from [`read_private_snapshot`].
pub fn read_private_snapshot_if_exists(
    path: impl AsRef<Path>,
    max_bytes: u64,
) -> io::Result<Option<(Metadata, Vec<u8>)>> {
    none_if_missing(read_private_snapshot(path, max_bytes))
}

// Reads the private file at a `Target`.
pub fn read_at(target: &Target<'_>, max_bytes: u64) -> io::Result<(Metadata, Vec<u8>)> {
    target.with_private(Access::Read, |opened| {
        read_snapshot(&opened.file, &opened.metadata, max_bytes)
    })
}

fn read_snapshot(
    file: &File,
    before: &Metadata,
    max_bytes: u64,
) -> io::Result<(Metadata, Vec<u8>)> {
    let bytes = read_bounded(file, before.len(), max_bytes)?;
    let after = file.metadata()?;
    if bytes.len() as u64 != before.len() || !unchanged(before, &after)? {
        return Err(refused_as(
            ErrorKind::InvalidData,
            Refusal::Changed,
            "file changed while reading",
        ));
    }

    Ok((before.clone(), bytes))
}

#[cfg(test)]
mod tests;
