use std::{
    io::{self, ErrorKind},
    os::fd::BorrowedFd,
};

#[cfg(not(target_os = "linux"))]
use rustix::fs::Dir;
#[cfg(target_os = "linux")]
use rustix::{fs::RawDir, io::Errno};

use super::Directory;
use crate::refusal::{Refusal, refused_as};

impl Directory {
    pub fn is_deleted(&self) -> bool {
        // The probe can move the read position, which duplicates of this descriptor share. Only a
        // directory that cannot be opened again, as after losing permissions, is read directly.
        #[cfg(target_os = "linux")]
        if let Ok(probe) = Self::reopen(self.as_fd()) {
            return read_detects_deletion(probe.as_fd());
        }

        read_detects_deletion(self.as_fd())
    }
}

// Linux returns `ENOENT` for a deleted directory. `Dir` hides it as the end of the listing.
// An empty listing alone is inconclusive because some file systems omit "." and "..".
#[cfg(target_os = "linux")]
pub fn read_detects_deletion(directory: BorrowedFd<'_>) -> bool {
    // No entry fits into an empty buffer, so this returns none. It needs no new descriptor, which
    // lost permissions could prevent.
    matches!(
        RawDir::new(directory, &mut []).next(),
        Some(Err(Errno::NOENT))
    )
}

// On macOS a stream opened before deletion can still list "." and "..". A new one lists nothing.
#[cfg(not(target_os = "linux"))]
pub fn read_detects_deletion(directory: BorrowedFd<'_>) -> bool {
    matches!(
        Dir::read_from(directory).map(|mut entries| entries.next()),
        Ok(None)
    )
}

pub fn deleted_directory() -> io::Error {
    refused_as(
        ErrorKind::Other,
        Refusal::DirectoryDeleted,
        "the private directory was deleted",
    )
}
