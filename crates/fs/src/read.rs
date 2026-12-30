//! Bounded reads of regular files.

use std::{
    fs::File,
    io::{self, ErrorKind, Read, Seek},
    path::Path,
};

use crate::{
    missing::none_if_missing,
    platform::OpenedFile,
    refusal::{Refusal, refused_as},
};

/// Reads a regular file of at most `max_bytes` bytes.
///
/// Follows links, including a symlink at the final name, like [`std::fs::read`].
/// Rejects a named pipe without waiting for data. Skips owner and permission checks.
/// For private files, [`read_private`](crate::read_private) checks both and refuses
/// symlinks at the file and its immediate parent.
///
/// Also reads a file with a [reserved name](crate::is_reserved_name). It can be the temporary
/// file of a write that is under way or was cut short, so its contents can be incomplete.
///
/// # Errors
///
/// Returns [`ErrorKind::FileTooLarge`] with [`Refusal::SizeLimit`] if the file exceeds the
/// limit. Returns [`ErrorKind::InvalidInput`] with [`Refusal::FileType`] if the opened file
/// is not a regular file. Opening or reading the file can also fail with a system error.
///
/// # Examples
///
/// ```
/// # let dir = tempfile::tempdir()?;
/// # let path = dir.path().join("settings.toml");
/// # std::fs::write(&path, b"port = 8080")?;
/// let bytes = kelson_fs::read_file(&path, 1024)?;
/// assert_eq!(bytes, b"port = 8080");
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn read_file(path: impl AsRef<Path>, max_bytes: u64) -> io::Result<Vec<u8>> {
    let opened = OpenedFile::open_following_links(path.as_ref())?;

    read_bounded(&opened.file, opened.metadata.len(), max_bytes)
}

/// Reads a regular file like [`read_file`], returning `None` on [`ErrorKind::NotFound`].
///
/// A missing parent or link target also gives `None`. An empty file gives `Some(Vec::new())`.
///
/// # Errors
///
/// Returns all other errors from [`read_file`].
///
/// # Examples
///
/// ```
/// # let dir = tempfile::tempdir()?;
/// let path = dir.path().join("overrides.toml");
/// assert_eq!(kelson_fs::read_file_if_exists(path, 1024)?, None);
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn read_file_if_exists(path: impl AsRef<Path>, max_bytes: u64) -> io::Result<Option<Vec<u8>>> {
    none_if_missing(read_file(path, max_bytes))
}

/// Reads from the current position of an open regular file to the end.
///
/// The limit applies to the remaining bytes. The read advances the file position
/// and can consume up to one byte past the limit on error. Other handles that
/// share this position should not read or seek during the call.
///
/// # Errors
///
/// Returns [`ErrorKind::InvalidInput`] with [`Refusal::FileType`] for a non-regular file
/// and [`ErrorKind::FileTooLarge`] with [`Refusal::SizeLimit`] for too many remaining bytes.
/// Also fails if checking the file, getting its position, or reading it fails.
///
/// # Examples
///
/// ```
/// use std::io::{Seek, Write};
///
/// let mut file = tempfile::tempfile()?;
/// file.write_all(b"v1:data")?;
/// file.seek(std::io::SeekFrom::Start(3))?;
/// assert_eq!(kelson_fs::read_open_file(&file, 4)?, b"data");
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn read_open_file(mut file: &File, max_bytes: u64) -> io::Result<Vec<u8>> {
    let metadata = OpenedFile::regular_metadata(file)?;
    let remaining = metadata.len().saturating_sub(file.stream_position()?);

    read_bounded(file, remaining, max_bytes)
}

// The file can grow after the length check, so also limit the read itself.
pub fn read_bounded(file: &File, length: u64, max_bytes: u64) -> io::Result<Vec<u8>> {
    if length > max_bytes {
        return Err(over_limit());
    }

    // Reserve one extra byte so the reader can detect the end of the file without growing the
    // buffer. A length that the allocator refuses fails here, before anything is read.
    let capacity = usize::try_from(length.saturating_add(1)).unwrap_or(usize::MAX);
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(capacity)?;
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;

    if bytes.len() as u64 > max_bytes {
        return Err(over_limit());
    }

    Ok(bytes)
}

fn over_limit() -> io::Error {
    refused_as(
        ErrorKind::FileTooLarge,
        Refusal::SizeLimit,
        "the file is larger than the limit of the read",
    )
}
