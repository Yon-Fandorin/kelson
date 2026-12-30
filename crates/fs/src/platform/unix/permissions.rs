//! Copies or sets access permissions on an open file.

use std::{
    fs::{File, Metadata, Permissions},
    io,
    os::unix::fs::{MetadataExt, PermissionsExt},
};

#[cfg(target_os = "macos")]
use exacl::AclEntry;
#[cfg(target_os = "linux")]
use rustix::io::Errno;

#[cfg(target_os = "macos")]
use super::macos;
#[cfg(target_os = "linux")]
use super::posix_acl::apply_posix_acl;
use crate::refusal::{Refusal, refused};

/// Copies the access permissions of one open file to another.
///
/// Available on Unix only.
///
/// To copy the ACL with different permission bits, use [`copy_permissions_with_mode`].
///
/// Keep `target` private while writing. Call this after the last write and before renaming
/// it. You can also call it on the open file before the first write. Those who can read
/// `source` can then read the unfinished file. Prevent concurrent changes to either file's
/// permissions.
///
/// The sticky bit carries over. The setuid and setgid bits are cleared. The owner and group
/// stay unchanged, so the owner and group permissions can apply to different accounts.
///
/// On Linux and macOS the source access ACL replaces any ACL the target inherited.
/// A source without an ACL clears the target ACL, even on Linux when the source file
/// system lacks ACL support. Other Unix systems copy only the permission bits.
///
/// On Linux you can open `source` with `O_PATH` even if you cannot read its contents.
/// This requires access to `/proc/thread-self/fd` and fails if the handle refers to a symlink
/// itself.
///
/// On macOS both files need paths the kernel can resolve. Permissions without a name,
/// such as generic rights, are skipped even in deny entries. A copied denial of `delete`
/// can prevent you from removing or renaming the target. A new file can inherit entries that
/// let others read it, whatever its mode, so create it in a directory that passes none on.
///
/// # Errors
///
/// Fails if permissions cannot be read or applied, including when a Linux target cannot
/// store the source ACL or, in a user namespace, an account in it. Changes are not rolled back. The
/// target may have no permission bits set or may already have the new ACL. Do not publish it on
/// error.
///
/// # Examples
///
/// ```
/// use std::{fs::File, io::Write};
/// use kelson_fs::copy_permissions;
/// # let dir = tempfile::tempdir()?;
/// # let path = dir.path().join("document");
/// # std::fs::write(&path, b"old")?;
///
/// let original = File::open(&path)?;
/// let mut next = tempfile::NamedTempFile::new_in(dir.path())?;
/// next.write_all(b"new")?;
/// copy_permissions(&original, next.as_file())?;
/// next.persist(&path)?;
/// # assert_eq!(std::fs::read(&path)?, b"new");
/// #
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn copy_permissions(source: &File, target: &File) -> io::Result<()> {
    copy_access(source, target, None)
}

/// Copies the access ACL of `source` to `target` and sets the permission bits to `permissions`.
///
/// Available on Unix only.
///
/// Use this when the target belongs to a different group and needs fewer permissions.
/// This never grants access beyond the final permissions. With [`copy_permissions`]
/// followed by [`File::set_permissions`], a group member could open the file between
/// calls and keep using it.
///
/// The sticky bit follows `permissions`. This clears setuid and setgid and ignores file
/// type bits. The owner and group stay unchanged. Keep the target private until this
/// call and prevent concurrent changes to either file's permissions.
///
/// On Linux the group bits set the ACL mask if present. The entries of the owning group and
/// of named users and groups stay intact, but the mask limits them. Clearing the group bits
/// therefore cuts off the named users too. Widening the mask beyond the source's group bits
/// can give those users and groups more access. You can open `source` with `O_PATH` as in
/// [`copy_permissions`].
///
/// On macOS the same path and ACL restrictions as for [`copy_permissions`] apply.
/// An allow entry can grant access even when the corresponding bits are clear.
/// A source without an ACL clears the target ACL on Linux and macOS. Other Unix
/// systems set only the bits.
///
/// # Errors
///
/// Fails if the permissions cannot be read or applied, as in [`copy_permissions`].
/// Changes are not rolled back. Do not publish the target on error.
///
/// # Examples
///
/// ```
/// use std::os::unix::fs::PermissionsExt;
/// use kelson_fs::copy_permissions_with_mode;
/// # let source = tempfile::NamedTempFile::new()?;
/// # let source = source.as_file();
/// # let target = tempfile::NamedTempFile::new()?;
/// # let target = target.as_file();
///
/// let mut permissions = source.metadata()?.permissions();
/// permissions.set_mode(permissions.mode() & !0o070);
/// copy_permissions_with_mode(source, target, permissions)?;
/// # assert_eq!(target.metadata()?.permissions().mode() & 0o070, 0);
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn copy_permissions_with_mode(
    source: &File,
    target: &File,
    permissions: Permissions,
) -> io::Result<()> {
    copy_access(source, target, Some(permissions))
}

fn copy_access(source: &File, target: &File, permissions: Option<Permissions>) -> io::Result<()> {
    let original = source.metadata()?;
    #[cfg(target_os = "linux")]
    if original.is_symlink() {
        return Err(Errno::LOOP.into());
    }

    #[cfg(target_os = "macos")]
    {
        let entries = macos::at_held_path(source, None, |path| macos::read_acl(path, &original))?;
        set_open_file_acl(target, &entries)?;
    }

    let permissions = permissions.unwrap_or_else(|| original.permissions());

    apply_permissions(target, permissions, Some((source, &original)))
}

/// Sets the permission bits of an open file.
///
/// Available on Unix only.
///
/// Unlike [`File::set_permissions`], this clears the access ACL on Linux and macOS,
/// including inherited entries. Other Unix systems set only the bits. The sticky bit
/// follows `permissions`. This clears setuid and setgid and ignores file type bits.
/// Prevent concurrent changes to the file's permissions.
///
/// You can pass [`Metadata::permissions`](std::fs::Metadata::permissions) directly. On Linux, the
/// group bits of a file with an access ACL are its mask. Passing them grants those rights to the
/// owning group. A directory's default ACL stays unchanged.
///
/// On macOS the file needs a path the kernel can resolve. Clearing its allow and deny
/// entries removes a denial of `delete`, but the parent can still deny `delete_child`.
///
/// # Errors
///
/// Fails if permissions cannot be read or set, or with [`Refusal::FileSystem`] if
/// the file system does not keep them. Changes are not rolled back. The file may
/// have no access bits set or may already have lost its ACL.
///
/// # Examples
///
/// ```
/// use std::{fs::Permissions, os::unix::fs::PermissionsExt};
/// use kelson_fs::set_exact_permissions;
///
/// let file = tempfile::NamedTempFile::new()?;
/// set_exact_permissions(file.as_file(), Permissions::from_mode(0o600))?;
/// # assert_eq!(file.as_file().metadata()?.permissions().mode() & 0o7777, 0o600);
/// #
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn set_exact_permissions(file: &File, permissions: Permissions) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    set_open_file_acl(file, &[])?;

    apply_permissions(file, permissions, None)
}

#[cfg(target_os = "macos")]
fn set_open_file_acl(file: &File, entries: &[AclEntry]) -> io::Result<()> {
    // Removing a denial must not expose the file through its old mode.
    file.set_permissions(Permissions::from_mode(0o000))?;
    // On exFAT an empty file gets another inode number when its mode is set.
    let opened = file.metadata()?;

    macos::at_held_path(file, None, |path| macos::write_acl(path, &opened, entries))
}

// `acl_source` is the file to copy the ACL from and its metadata from before the copy. Linux
// compares that metadata with the file to notice a change. On macOS the caller has already
// installed the ACL using the path it holds.
#[cfg_attr(
    not(target_os = "linux"),
    allow(unused_variables, reason = "only Linux reads the ACL by descriptor")
)]
pub fn apply_permissions(
    target: &File,
    permissions: Permissions,
    acl_source: Option<(&File, &Metadata)>,
) -> io::Result<()> {
    let mode = permissions.mode() & 0o1777;
    #[cfg(target_os = "linux")]
    apply_posix_acl(target, mode, acl_source)?;
    #[cfg(not(target_os = "linux"))]
    target.set_permissions(Permissions::from_mode(mode))?;

    if target.metadata()?.mode() & 0o7777 != mode {
        return Err(refused(
            Refusal::FileSystem,
            "the file did not keep the requested permissions. Use a file system that keeps Unix \
             permissions",
        ));
    }

    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
