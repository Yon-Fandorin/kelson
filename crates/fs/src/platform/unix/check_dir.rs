//! Checks directory ownership, write permissions, and deletion.

use std::{io, os::unix::fs::MetadataExt};

use rustix::process::geteuid;

use super::{Directory, deletion::deleted_directory};
use crate::refusal::{Refusal, refused};

impl Directory {
    pub fn check_private_dir(&self) -> io::Result<()> {
        let metadata = self.metadata()?;
        if metadata.uid() != geteuid().as_raw() {
            return Err(refused(
                Refusal::Owner,
                "the private directory belongs to another user; give it to the process user with \
                 `chown`",
            ));
        }

        if metadata.mode() & 0o022 != 0 {
            return Err(refused(
                Refusal::Mode,
                "other users can write to the private directory; run `chmod go-w` on it",
            ));
        }

        Ok(())
    }

    // Checks a held directory, which must still exist and still be private.
    pub fn check_held(&self) -> io::Result<()> {
        let checked = self.check_private_dir();
        // Ask after the check, so that a deletion during the check is reported as one. Linux
        // usually drops every link of a deleted directory, but macOS keeps the count.
        let deleted = if cfg!(target_os = "macos") {
            self.is_deleted()
        } else {
            self.metadata().is_ok_and(|metadata| metadata.nlink() == 0)
        };

        if deleted {
            return Err(deleted_directory());
        }

        checked
    }

    // Also reads the directory, because overlayfs keeps the links of a deleted directory that came
    // from a lower layer. This runs only when a directory is first held and after a `NotFound`,
    // because reading a merged overlayfs directory takes time in proportion to its size.
    pub fn check_held_by_listing(&self) -> io::Result<()> {
        let checked = self.check_held();
        if self.is_deleted() {
            return Err(deleted_directory());
        }

        checked
    }
}
