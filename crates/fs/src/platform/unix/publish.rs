//! Gives a file or directory its name, over what has it or only if the name is free.

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
use std::os::unix::ffi::OsStrExt;
use std::{
    ffi::OsStr,
    io::{self, ErrorKind},
};

use rustix::fs::{AtFlags, linkat, renameat};
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
use rustix::{
    fs::{RenameFlags, renameat_with, statat},
    io::Errno,
};

use super::Directory;
use crate::refusal::{Refusal, refused_as};

impl Directory {
    pub fn replace(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        Ok(renameat(self.as_fd(), from, self.as_fd(), to)?)
    }

    // Gives `from` the name `to`, which fails with `AlreadyExists` if `to` is taken. Returns
    // whether `from` stays as a second name of the file.
    pub fn install_new(&self, from: &OsStr, to: &OsStr) -> io::Result<bool> {
        self.install_new_by(from, to, Self::rename_new)
    }

    // A rename leaves the file under one name, also if the process dies, so a hard link is made
    // only where `rename` is unsupported. Every other failure of `rename` stands.
    fn install_new_by(
        &self,
        from: &OsStr,
        to: &OsStr,
        rename: impl FnOnce(&Self, &OsStr, &OsStr) -> io::Result<()>,
    ) -> io::Result<bool> {
        match rename(self, from, to) {
            Ok(()) => Ok(false),
            Err(error) if error.kind() == ErrorKind::Unsupported => {
                linkat(self.as_fd(), from, self.as_fd(), to, AtFlags::empty())?;

                Ok(true)
            },
            Err(error) => Err(error),
        }
    }

    // Renames `from` to `to`, which fails with `AlreadyExists` if `to` is taken.
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    pub fn rename_new(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        // rustix answers a NUL byte with `EINVAL`, which would read as a file system without
        // this rename.
        if [from, to].iter().any(|name| name.as_bytes().contains(&0)) {
            return Err(Errno::INVAL.into());
        }

        // macOS takes a rename of a name to itself as done.
        if from == to {
            statat(self.as_fd(), from, AtFlags::SYMLINK_NOFOLLOW)?;

            return Err(Errno::EXIST.into());
        }

        renameat_with(self.as_fd(), from, self.as_fd(), to, RenameFlags::NOREPLACE)
            .map_err(rename_new_failure)
    }

    #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
    pub fn rename_new(&self, _from: &OsStr, _to: &OsStr) -> io::Result<()> {
        Err(cannot_rename_new())
    }
}

// A file system or a kernel that cannot rename without replacing answers with one of these codes.
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn rename_new_failure(error: Errno) -> io::Error {
    if matches!(error, Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) {
        return cannot_rename_new();
    }

    error.into()
}

fn cannot_rename_new() -> io::Error {
    refused_as(
        ErrorKind::Unsupported,
        Refusal::FileSystem,
        "the file system cannot rename without replacing",
    )
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests;
