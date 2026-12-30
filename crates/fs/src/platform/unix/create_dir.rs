//! Creates a private directory. On macOS it uses a temporary name when possible.

#[cfg(target_os = "macos")]
use std::io::ErrorKind;
use std::{
    ffi::OsStr,
    fs::Permissions,
    io,
    os::unix::fs::{MetadataExt, PermissionsExt},
};

use rustix::fs::{Mode, mkdirat};
#[cfg(target_os = "macos")]
use rustix::{
    fs::{AtFlags, statat, unlinkat},
    io::Errno,
};

use super::Directory;
#[cfg(target_os = "macos")]
use super::macos;
#[cfg(target_os = "macos")]
use crate::{
    platform::make_staged,
    refusal::{Refusal, refused_as},
};

impl Directory {
    pub fn create_private_dir(&self, name: &OsStr) -> io::Result<()> {
        // macOS passes entries that allow access on to a new directory, and they are there until
        // this call removes them. So it does that under a temporary name where it can, and a
        // process that dies on the way leaves only that.
        #[cfg(target_os = "macos")]
        if self.lets_new_directories_be_renamed() {
            match self.create_private_dir_by_rename(name) {
                Err(error) if error.kind() == ErrorKind::Unsupported => {},
                result => return result,
            }
        }

        self.create_private_dir_in_place(name)
    }

    // Makes the directory under `name` and then makes it private there.
    fn create_private_dir_in_place(&self, name: &OsStr) -> io::Result<()> {
        mkdirat(self.as_fd(), name, Mode::RWXU)?;
        let made = self.open_new_dir(name);
        #[cfg(target_os = "macos")]
        let made = made.inspect_err(|_| {
            // A directory that kept an entry that allows access would pass a later check. One that
            // is not empty stays.
            let _ = unlinkat(self.as_fd(), name, AtFlags::REMOVEDIR);
        });

        made?.check_private_dir()
    }

    // Returns whether a new directory here can still be renamed, as far as the ACL tells. It is
    // `false` when the ACL cannot be read, so that the directory is then made in place.
    #[cfg(target_os = "macos")]
    fn lets_new_directories_be_renamed(&self) -> bool {
        self.metadata()
            .and_then(|metadata| self.read_acl(None, &metadata))
            .is_ok_and(|entries| !macos::keeps_new_directories_in_place(&entries))
    }

    // Makes the directory under a temporary name and publishes it. Fails as `Unsupported` if the
    // file system cannot rename without replacing.
    #[cfg(target_os = "macos")]
    fn create_private_dir_by_rename(&self, name: &OsStr) -> io::Result<()> {
        // A taken name is reported before anything is made, as `mkdirat` reports it, also where
        // nothing can be made.
        match statat(self.as_fd(), name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => return Err(Errno::EXIST.into()),
            Err(Errno::NOENT) => {},
            Err(error) => return Err(error.into()),
        }

        let (temporary, ()) = make_staged(self.name_base(), |temporary| {
            Ok(mkdirat(self.as_fd(), temporary, Mode::RWXU)?)
        })?;

        self.publish_new_dir(&temporary, name)
    }

    // Makes the directory `temporary`, which was just made, private and then gives it the name
    // `name`, only if that is free. On a failure it is removed if it is empty.
    #[cfg(target_os = "macos")]
    fn publish_new_dir(&self, temporary: &OsStr, name: &OsStr) -> io::Result<()> {
        // The handle is closed before the rename, which some file systems refuse for an open
        // directory.
        let published = self
            .open_new_dir(temporary)
            .and_then(|made| made.check_private_dir())
            .and_then(|()| self.rename_new(temporary, name));

        published.inspect_err(|_| {
            // Only an empty directory can be removed, so what another account put into it stays.
            let _ = unlinkat(self.as_fd(), temporary, AtFlags::REMOVEDIR);
        })
    }

    // Opens the directory `name`, which was just made, and gives its owner the permissions that the
    // umask took. On macOS it loses the entries that allow access, and if it had any it must then
    // be empty.
    fn open_new_dir(&self, name: &OsStr) -> io::Result<Self> {
        let made = self.open_child(name)?;
        let metadata = made.metadata()?;
        let mode = metadata.mode() & 0o7777;
        // The mode is set only where the owner lacks a permission, because not every file system
        // can set it. The other bits are passed as they are, such as a setgid bit from the parent.
        // On macOS this comes before `entries`, which needs the search permission.
        if mode & 0o700 != 0o700 {
            made.set_permissions(Permissions::from_mode(mode | 0o700))?;
        }

        #[cfg(target_os = "macos")]
        {
            // Read before the entries go, because a held directory can need the removal a second
            // time, which then finds none.
            let passed_on = made
                .read_acl(None, &metadata)?
                .iter()
                .any(|entry| entry.allow);
            made.keep_private(None, &metadata)?;
            // An account that such an entry names could have put something in. From here on only
            // the owner can, so looking once is enough. Without one, only the owner ever could, and
            // another call of the same user may already be using the directory.
            if passed_on && made.entries()?.next().transpose()?.is_some() {
                return Err(refused_as(
                    ErrorKind::Other,
                    Refusal::Changed,
                    "the new private directory was not empty once it was private, so it stays, \
                     under its name or a temporary `~*.KFS` one beside it; check who owns what is \
                     in it before you use or remove it",
                ));
            }
        }

        Ok(made)
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests;
