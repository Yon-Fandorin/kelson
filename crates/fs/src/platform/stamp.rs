use std::{fs::File, io};
#[cfg(unix)]
use std::{fs::Metadata, os::unix::fs::MetadataExt};

#[cfg(windows)]
use winapi_util::file::information;

#[cfg(unix)]
use super::unix;
#[cfg(windows)]
use super::windows;

/// An open file's identity, length and modification time.
///
/// Compare stamps before and after using a file. On Unix the identity is the device and
/// inode number. On Windows it is the volume serial number and file index. Keep the file
/// open while comparing, since the file system can reuse its number after deletion.
/// Stamping the same handle twice cannot tell you whether its path now names another file.
///
/// On Unix, the stamp also includes the inode change time. Changing the owner or
/// group, setting permissions (even to the same mode), renaming the file or adding
/// or removing a hard link can advance this time. When [`write_private`](crate::write_private)
/// replaces a file, the stamp of the old file you still have open can change.
/// If the stamps differ across a read, retry it because the contents may be unchanged.
///
/// On Windows, the stamp misses same-length rewrites if the writer restores the
/// modification time. It also misses changes to attributes, ownership or permissions
/// alone. Check ownership and permissions separately if they matter.
///
/// Even when a file system stores nanoseconds, timestamps can advance in millisecond
/// steps and hide a quick rewrite of the same length.
/// Windows can also delay timestamp updates until a writer closes its handle.
/// Use a lock if you need to exclude concurrent changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileStamp {
    id: (u64, u64),
    len: u64,
    #[cfg(unix)]
    modified: (i64, i64),
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(windows)]
    modified: Option<u64>,
}

impl FileStamp {
    /// Reads a stamp from the open file without changing its position.
    ///
    /// On Unix, use `FileStamp::from(&metadata)` if you already have the file's metadata.
    ///
    /// # Errors
    ///
    /// Fails if the system cannot read the file's metadata.
    pub fn of(file: &File) -> io::Result<Self> {
        #[cfg(unix)]
        {
            Ok(Self::from(&file.metadata()?))
        }
        #[cfg(windows)]
        {
            let info = information(file)?;

            Ok(Self {
                id: windows::file_id(&info),
                len: info.file_size(),
                modified: info.last_write_time(),
            })
        }
    }
}

/// Builds a stamp from metadata without another lookup. Available on Unix only.
#[cfg(unix)]
impl From<&Metadata> for FileStamp {
    fn from(metadata: &Metadata) -> Self {
        Self {
            id: unix::file_id(metadata),
            len: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: unix::change_time(metadata),
        }
    }
}

#[cfg(test)]
mod tests;
