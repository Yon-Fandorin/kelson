//! Checks private files and sets permissions on new ones.

use std::{
    ffi::OsStr,
    fs::{File, Metadata, Permissions},
    io,
    os::unix::fs::{MetadataExt, PermissionsExt},
};

use rustix::process::geteuid;

use super::Directory;
use crate::{
    platform::OpenedFile,
    refusal::{Refusal, refused},
};

impl Directory {
    pub fn check_private_file(&self, opened: &OpenedFile) -> io::Result<()> {
        check_permissions(&opened.metadata)
    }

    // Checks a sidecar, which another library makes. It passes the same check as any private file.
    pub fn check_sidecar_file(&self, opened: &OpenedFile) -> io::Result<()> {
        self.check_private_file(opened)
    }

    #[cfg_attr(
        not(target_os = "macos"),
        allow(unused_variables, reason = "only macOS changes the ACL by path")
    )]
    pub fn make_private(&self, name: &OsStr, file: &mut File) -> io::Result<()> {
        // Remove inherited grants before setting the mode or writing any data.
        #[cfg(target_os = "macos")]
        self.keep_private(Some(name), &file.metadata()?)?;
        file.set_permissions(Permissions::from_mode(0o600))?;
        let metadata = file.metadata()?;
        // No command on the file would help, because the file system chose its owner or mode.
        if metadata.uid() != geteuid().as_raw() || metadata.mode() & 0o7777 != 0o600 {
            return Err(refused(
                Refusal::FileSystem,
                "the new private file did not get the process user as its owner and mode 0600; use \
                 a file system that keeps Unix permissions",
            ));
        }

        Ok(())
    }
}

fn check_permissions(metadata: &Metadata) -> io::Result<()> {
    if metadata.uid() != geteuid().as_raw() {
        return Err(refused(
            Refusal::Owner,
            "the private file belongs to another user; give it to the process user with `chown`",
        ));
    }

    if metadata.mode() & 0o077 != 0 {
        return Err(refused(
            Refusal::Mode,
            "other users can access the private file; run `chmod 600` on it",
        ));
    }

    Ok(())
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests;
