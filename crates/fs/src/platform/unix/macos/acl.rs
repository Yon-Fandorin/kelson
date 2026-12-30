use std::{
    fs::{self, Metadata},
    io::{self, ErrorKind},
    os::unix::fs::MetadataExt,
    path::Path,
};

use exacl::{AclEntry, AclOption, Flag, Perm, getfacl, setfacl};
use rustix::io::Errno;

use crate::refusal::{Refusal, refused, refused_as};

// Removes the entries that allow access from `created`, a private file or directory that this call
// made. Those that only deny access stay. A file whose entries deny deleting it is refused,
// because the system could refuse to rename it or to remove its temporary name.
pub fn keep_private(path: &Path, created: &Metadata) -> io::Result<()> {
    let mut entries = read_acl(path, created)?;
    if !created.is_dir()
        && entries
            .iter()
            .any(|entry| !entry.allow && entry.perms.contains(Perm::DELETE))
    {
        return Err(refused(
            Refusal::Acl,
            "new files in the directory inherit a macOS ACL entry that denies deleting them; find \
             it with `ls -lde` and remove it from the directory with `chmod -a# <n>`",
        ));
    }

    entries.retain(|entry| !entry.allow);

    write_acl(path, created, &entries)
}

// Returns whether a directory with these `entries` can keep a new directory in it from being
// renamed or removed: it denies deleting what is in it, or passes a denial of deletion on to the
// new one. Which accounts an entry names is not looked at.
pub fn keeps_new_directories_in_place(entries: &[AclEntry]) -> bool {
    entries.iter().any(|entry| {
        !entry.allow
            && (entry.perms.contains(Perm::DELETE_CHILD)
                || entry.perms.contains(Perm::DELETE)
                    && entry.flags.contains(Flag::DIRECTORY_INHERIT))
    })
}

// Removes `delete` from the entries of `opened` that deny, so that a temporary file can be
// removed. What they keep others from reading or writing stays.
pub fn lift_delete_denials(path: &Path, opened: &Metadata) -> io::Result<()> {
    let mut entries = read_acl(path, opened)?;
    for entry in entries.iter_mut().filter(|entry| !entry.allow) {
        entry.perms.remove(Perm::DELETE);
    }

    entries.retain(|entry| !entry.perms.is_empty());

    write_acl(path, opened, &entries)
}

// Returns the entries of the ACL of `opened`, which is at `path`.
pub fn read_acl(path: &Path, opened: &Metadata) -> io::Result<Vec<AclEntry>> {
    // The ACL API takes a path. Check its identity against the open file on both sides.
    check_identity(path, opened)?;
    let entries = read_entries(path)?;
    check_identity(path, opened)?;

    Ok(entries)
}

// Makes `entries` the whole ACL of `opened`, which is at `path`. It is read back, because the file
// must not keep another entry or lack one of these. The ACL library reads and writes only the
// permissions that it names, so another one is neither written nor compared.
pub fn write_acl(path: &Path, opened: &Metadata, entries: &[AclEntry]) -> io::Result<()> {
    // Also leaves a file system without ACLs alone when there is nothing to change.
    if read_acl(path, opened)? == entries {
        return Ok(());
    }

    setfacl(&[path], entries, AclOption::SYMLINK_ACL)
        .map_err(|error| without_path(&error, "could not set a macOS ACL"))?;
    if read_acl(path, opened)? != entries {
        return Err(refused(
            Refusal::FileSystem,
            "the new file or directory did not keep the macOS ACL it was given; use a file system \
             that keeps macOS ACLs",
        ));
    }

    Ok(())
}

fn read_entries(path: &Path) -> io::Result<Vec<AclEntry>> {
    getfacl(path, AclOption::SYMLINK_ACL)
        .map_err(|error| without_path(&error, "could not read a macOS ACL"))
}

// The ACL library puts the path into its errors and drops the code of the system, so a denial gets
// the code back and no error keeps the path.
fn without_path(error: &io::Error, what: &'static str) -> io::Error {
    match error.kind() {
        ErrorKind::PermissionDenied => Errno::ACCESS.into(),
        ErrorKind::NotFound => Errno::NOENT.into(),
        kind => io::Error::new(kind, what),
    }
}

fn check_identity(path: &Path, opened: &Metadata) -> io::Result<()> {
    let named = fs::symlink_metadata(path)?;
    if named.dev() != opened.dev() || named.ino() != opened.ino() {
        return Err(refused_as(
            ErrorKind::Other,
            Refusal::Changed,
            "the path led to another file during the ACL check; try again",
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests;
