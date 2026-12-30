use std::{
    ffi::OsStr,
    io::{self, ErrorKind},
    path::Path,
};

use super::staging::reject_reserved;
#[cfg(windows)]
use crate::platform::windows;
use crate::{
    platform::Directory,
    refusal::{Refusal, refused_as},
};

// One entry of an open directory: the directory handle together with the name of the entry.
pub struct Target<'a> {
    pub directory: Directory,
    pub name: &'a OsStr,
}

impl<'a> Target<'a> {
    // Opens the parent directory of `path` for this one call.
    pub fn open(path: &'a Path) -> io::Result<Self> {
        let name = path.file_name().ok_or_else(invalid_file_name)?;
        reject_reserved(name)?;

        // Path::file_name strips trailing separators and "." components.
        let bytes = path.as_os_str().as_encoded_bytes();
        if bytes.ends_with(b"/") || bytes.ends_with(b"/.") {
            return Err(invalid_file_name());
        }

        #[cfg(windows)]
        windows::validate_path(path)?;

        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let directory = Directory::open(parent)?;

        Ok(Self { directory, name })
    }

    // Names a file in a directory that is already open.
    pub fn new(directory: &Directory, name: &'a OsStr) -> io::Result<Self> {
        reject_reserved(name)?;

        Self::any_name(directory, name)
    }

    // Also accepts a reserved name. Only removal may use it, to clear a leftover temporary file.
    pub fn any_name(directory: &Directory, name: &'a OsStr) -> io::Result<Self> {
        let path = Path::new(name);
        // `Path` drops separators and "." components around a name, so compare the whole argument.
        if path.file_name() != Some(name) {
            return Err(refused_as(
                ErrorKind::InvalidInput,
                Refusal::InvalidName,
                "expected a single file name, not a path",
            ));
        }

        #[cfg(windows)]
        {
            windows::validate_path(path)?;
            windows::reject_device_name(name)?;
        }

        Ok(Self {
            directory: directory.try_clone()?,
            name,
        })
    }
}

// Returns the path of the directory itself, for an open that must not follow a link there. On Unix
// a trailing separator or "/." makes the open follow a symlink despite NOFOLLOW.
pub fn directory_itself(path: &Path) -> &Path {
    path.components().as_path()
}

pub fn invalid_file_name() -> io::Error {
    refused_as(
        ErrorKind::InvalidInput,
        Refusal::InvalidName,
        "expected a path ending in a file name",
    )
}
