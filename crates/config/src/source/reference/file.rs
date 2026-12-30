//! The files that `${file:path}` references name, each read once per load.

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::{
    collections::{HashMap, hash_map::Entry},
    ffi::OsString,
    fs::File,
    io::{self, ErrorKind, Read},
    path::Path,
};

#[cfg(unix)]
use rustix::fs::OFlags;
#[cfg(windows)]
use winapi_util::file::typ as handle_type;

const MAX_BYTES: u64 = 1024 * 1024;

const NOT_REGULAR: &str = "referenced file is not a regular file";

pub struct Files<'a> {
    // Where relative paths start.
    directory: &'a Path,
    // Path equality ignores a trailing slash or `/.`, which can change whether the file opens.
    texts: HashMap<OsString, String>,
}

impl<'a> Files<'a> {
    pub fn new(directory: &'a Path) -> Self {
        Self {
            directory,
            texts: HashMap::new(),
        }
    }

    pub fn read(&mut self, path: &str) -> Result<&str, &'static str> {
        let path = self.directory.join(path).into_os_string();
        let text = match self.texts.entry(path) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let text = read_text(Path::new(entry.key()))?;

                entry.insert(text)
            },
        };

        Ok(text)
    }
}

// Reads a file's text without its last line ending. Owners, permissions and links are not
// checked, so that Docker and Kubernetes secret mounts work as they are.
fn read_text(path: &Path) -> Result<String, &'static str> {
    let file = open(path).map_err(|error| match error.kind() {
        // Windows refuses to open a directory as a file.
        ErrorKind::PermissionDenied if path.is_dir() => NOT_REGULAR,
        _ => failure(&error),
    })?;

    if !is_regular(&file).map_err(|error| failure(&error))? {
        return Err(NOT_REGULAR);
    }

    // The size in the metadata can differ from what the file holds, so limit the bytes read.
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| failure(&error))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("referenced file too large");
    }

    let mut text = String::from_utf8(bytes).map_err(|_| "expected UTF-8 referenced file")?;
    if text.ends_with('\n') {
        text.pop();
        if text.ends_with('\r') {
            text.pop();
        }
    }

    if text.is_empty() {
        return Err("empty referenced file");
    }

    Ok(text)
}

// `O_NONBLOCK` keeps the open of a FIFO from waiting for a writer.
#[cfg(unix)]
fn open(path: &Path) -> io::Result<File> {
    let flags = OFlags::NONBLOCK | OFlags::NOCTTY;

    File::options()
        .read(true)
        .custom_flags(flags.bits().cast_signed())
        .open(path)
}

#[cfg(not(unix))]
fn open(path: &Path) -> io::Result<File> {
    File::open(path)
}

// A pipe or a console opens like a file on Windows, and reading one can wait forever.
#[cfg(windows)]
fn is_regular(file: &File) -> io::Result<bool> {
    Ok(handle_type(file)?.is_disk() && file.metadata()?.is_file())
}

#[cfg(not(windows))]
fn is_regular(file: &File) -> io::Result<bool> {
    Ok(file.metadata()?.is_file())
}

fn failure(error: &io::Error) -> &'static str {
    match error.kind() {
        ErrorKind::NotFound => "referenced file not found",
        ErrorKind::PermissionDenied => "referenced file permission denied",
        _ => "cannot read referenced file",
    }
}
