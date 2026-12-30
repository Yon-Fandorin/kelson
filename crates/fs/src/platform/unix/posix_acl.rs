//! Applies a Linux access ACL and checks the result.

use std::{
    fs::{File, Metadata, Permissions},
    io::{self, ErrorKind},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, PermissionsExt},
    },
};

use rustix::{
    fs::{
        XattrFlags, fgetxattr, fgetxattr_query, fremovexattr, fsetxattr, getxattr, getxattr_query,
    },
    io::Errno,
};

use super::acl_mode::set_acl_mode;
use crate::refusal::{Refusal, refused, refused_as};

const ACCESS_ACL: &str = "system.posix_acl_access";

pub fn apply_posix_acl(
    target: &File,
    mode: u32,
    source: Option<(&File, &Metadata)>,
) -> io::Result<()> {
    let acl = match source {
        Some((source, original)) => source_acl(source, original, mode)?,
        None => None,
    };

    if let Some(entries) = &acl {
        // The ACL sets all nine access bits at once. Setting them first could unmask
        // inherited entries. Reducing them later would briefly grant the source's rights.
        target.set_permissions(Permissions::from_mode(mode & 0o1000))?;
        fsetxattr(target, ACCESS_ACL, entries, XattrFlags::empty())?;
    } else {
        if access_acl(target)?.is_some() {
            // Dropping the ACL turns its mask into ordinary group permissions.
            target.set_permissions(Permissions::from_mode(0o000))?;
            fremovexattr(target, ACCESS_ACL)?;
        }

        target.set_permissions(Permissions::from_mode(mode))?;
    }

    if access_acl(target)? != acl {
        return Err(refused(
            Refusal::FileSystem,
            "the file did not keep the requested access ACL. Use a file system that keeps POSIX ACLs",
        ));
    }

    Ok(())
}

// Checks that the source mode still matches `original` and returns its ACL adjusted to `mode`.
fn source_acl(source: &File, original: &Metadata, mode: u32) -> io::Result<Option<Vec<u8>>> {
    let mut acl = match access_acl(source) {
        // An O_PATH descriptor names the file but does not support fgetxattr. A thread can
        // have its own descriptors, and `/proc/self` shows only those of the main thread.
        Err(Errno::BADF) => {
            let path = format!("/proc/thread-self/fd/{}", source.as_raw_fd());

            read_acl(getxattr_query(&path, ACCESS_ACL), |buf| {
                getxattr(&path, ACCESS_ACL, buf)
            })?
        },
        result => result?,
    };

    // If the ACL went away, its old mask could become ordinary group permissions.
    let original_mode = original.mode() & 0o1777;
    if source.metadata()?.mode() & 0o1777 != original_mode {
        return Err(refused_as(
            ErrorKind::Other,
            Refusal::Changed,
            "the document's permissions changed during the copy; try again",
        ));
    }

    if let Some(entries) = &mut acl
        && mode != original_mode
    {
        set_acl_mode(entries, mode)?;
    }

    Ok(acl)
}

fn access_acl(file: &File) -> Result<Option<Vec<u8>>, Errno> {
    read_acl(fgetxattr_query(file, ACCESS_ACL), |buf| {
        fgetxattr(file, ACCESS_ACL, buf)
    })
}

fn read_acl(
    size: Result<usize, Errno>,
    read: impl FnOnce(&mut [u8]) -> Result<usize, Errno>,
) -> Result<Option<Vec<u8>>, Errno> {
    let size = match size {
        Ok(size) => size,
        Err(Errno::NODATA | Errno::OPNOTSUPP) => return Ok(None),
        Err(error) => return Err(error),
    };

    let mut entries = vec![0; size];
    let len = read(&mut entries)?;
    entries.truncate(len);

    Ok(Some(entries))
}
