//! Checks whether a staged file can replace a document without changing its owner or group.

use std::{
    ffi::OsStr,
    fs::{File, Metadata},
    io,
    os::unix::fs::MetadataExt,
};

use super::Directory;
use crate::{
    platform::OpenedFile,
    refusal::{Refusal, refused},
};

impl Directory {
    // Checks the replacement before writing any part of the document.
    #[cfg_attr(
        not(target_os = "macos"),
        allow(unused_variables, reason = "only macOS changes the ACL by path")
    )]
    pub fn prepare_replacement(
        &self,
        source: &OpenedFile,
        staged_name: &OsStr,
        file: &mut File,
    ) -> io::Result<()> {
        let staged = file.metadata()?;
        // The entries that the directory passed on go before anything is written, so that only the
        // document's own say who else can read the replacement.
        #[cfg(target_os = "macos")]
        self.write_acl(staged_name, &staged, &[])?;

        check_replaceable(&source.metadata, &staged)
    }
}

// Checks that `staged`, the new file, can take the place of the document `original` without a
// change of owner or group.
fn check_replaceable(original: &Metadata, staged: &Metadata) -> io::Result<()> {
    if staged.mode() & 0o7077 != 0 {
        return Err(refused(
            Refusal::FileSystem,
            "the new file in the document's directory is open to other users; use a file system \
             that keeps Unix permissions",
        ));
    }

    if original.uid() != staged.uid() {
        return Err(refused(
            Refusal::Owner,
            "the document belongs to another user, and a replacement would change its owner; give \
             it to the process user with `chown`",
        ));
    }

    if original.gid() != staged.gid() {
        return Err(refused(
            Refusal::Group,
            "a new file in the document's directory would belong to another group; before you give \
             the document that group with `chgrp`, check who would then be able to read it",
        ));
    }

    Ok(())
}

#[cfg(test)]
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod tests;
