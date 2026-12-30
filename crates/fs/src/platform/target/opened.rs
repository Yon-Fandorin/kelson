//! Opens a file by path and checks an open file with the metadata read from its handle.

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::{
    fs::{File, Metadata},
    io::{self, ErrorKind},
    path::Path,
};

#[cfg(unix)]
use rustix::fs::{Mode, OFlags, open};
#[cfg(windows)]
use winapi_util::file::{information, typ as handle_type};
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

#[cfg(unix)]
use crate::platform::unix;
#[cfg(windows)]
use crate::platform::windows;
use crate::refusal::{Refusal, refused_as};

// An opened file handle together with the metadata read from that handle.
pub struct OpenedFile {
    pub file: File,
    pub metadata: Metadata,
}

impl OpenedFile {
    // Opens the path directly so that links in the parent and at the file are both followed.
    pub fn open_following_links(path: &Path) -> io::Result<Self> {
        #[cfg(unix)]
        let file = {
            // Opening a FIFO must not wait for a writer.
            let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY;

            File::from(open(path, flags, Mode::empty())?)
        };

        // Allow opening a directory so the type check can report it.
        #[cfg(windows)]
        let file = File::options()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;

        let metadata = Self::regular_metadata(&file)?;

        Ok(Self { file, metadata })
    }

    pub fn new(file: File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        #[cfg(windows)]
        windows::reject_reparse(&metadata)?;
        check_regular(&metadata)?;

        Ok(Self { file, metadata })
    }

    // A pipe or console can block on read and may have no file metadata on Windows.
    pub fn regular_metadata(file: &File) -> io::Result<Metadata> {
        #[cfg(windows)]
        if !handle_type(file)?.is_disk() {
            return Err(not_regular());
        }

        let metadata = file.metadata()?;
        check_regular(&metadata)?;

        Ok(metadata)
    }

    // Returns the metadata only when the file has exactly one hard link, and rejects it
    // otherwise.
    pub fn single_link_metadata(&self) -> io::Result<Metadata> {
        #[cfg(unix)]
        let links = self.metadata.nlink();
        #[cfg(windows)]
        let links = information(&self.file)?.number_of_links();
        if links != 1 {
            return Err(refused_as(
                ErrorKind::InvalidInput,
                Refusal::HardLinks,
                "expected a file with exactly one hard link",
            ));
        }

        Ok(self.metadata.clone())
    }

    // Returns the device and file numbers, which tell files apart while they are open.
    pub fn id(&self) -> io::Result<(u64, u64)> {
        #[cfg(unix)]
        let id = unix::file_id(&self.metadata);
        #[cfg(windows)]
        let id = windows::file_id(&information(&self.file)?);

        Ok(id)
    }

    // Returns whether the file gained or lost a hard link since it was opened, or only its change
    // time moved. Where a new file is published by a hard link, removing its temporary name does
    // both, and on ext4 the count can drop before the time moves, so an open in between sees only
    // the second. A failed lookup counts as no change.
    pub fn status_changed(&self) -> bool {
        #[cfg(unix)]
        let changed = self.file.metadata().is_ok_and(|now| {
            now.nlink() != self.metadata.nlink()
                || unix::only_change_time_moved(&self.metadata, &now).is_ok_and(|moved| moved)
        });

        // Windows moves a new file to its name, so it never has a second name on the way, and its
        // metadata has no change time.
        #[cfg(windows)]
        let changed = false;

        changed
    }
}

fn check_regular(metadata: &Metadata) -> io::Result<()> {
    if !metadata.is_file() {
        return Err(not_regular());
    }

    Ok(())
}

fn not_regular() -> io::Error {
    refused_as(
        ErrorKind::InvalidInput,
        Refusal::FileType,
        "expected a regular file",
    )
}
