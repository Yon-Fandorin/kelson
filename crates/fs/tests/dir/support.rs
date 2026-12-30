#[cfg(windows)]
use std::process::Command;
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use kelson_fs::{LockMode, PrivateDir, WriteError, create_private_dir};
use tempfile::{TempDir, tempdir};

// How long a test keeps provoking a race.
pub const RACE_TIME: Duration = Duration::from_secs(1);

// Returns the names that the held directory lists, in order.
pub fn listed(dir: &PrivateDir) -> io::Result<Vec<OsString>> {
    let mut names = dir.names()?.collect::<io::Result<Vec<_>>>()?;
    names.sort();

    Ok(names)
}

// Creates a private directory inside a temporary one, which removes it when dropped.
pub fn state() -> io::Result<(TempDir, PathBuf)> {
    let root = tempdir()?;
    let path = root.path().join("state");
    create_private_dir(&path)?;

    Ok((root, path))
}

pub fn names(path: &Path) -> io::Result<Vec<OsString>> {
    let mut names = fs::read_dir(path)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort();

    Ok(names)
}

#[cfg(windows)]
pub fn junction(link: &Path, target: &Path) {
    let status = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .status();
    assert!(status.is_ok_and(|status| status.success()), "mklink failed");
}

// Returns the results of reading, writing, creating, and locking the named file.
pub fn open_results(dir: &PrivateDir, name: &str) -> [io::Result<()>; 7] {
    [
        dir.read_private(name, 1).map(drop),
        // A missing file is `None` here, so only a failure that is not about that is an error.
        dir.read_private_if_exists(name, 1).map(drop),
        dir.read_private_snapshot_if_exists(name, 1).map(drop),
        dir.write_private(name, "").map_err(unpublished),
        dir.create_private(name, "").map_err(unpublished),
        dir.lock(name, LockMode::Shared).map(drop),
        dir.try_lock(name, LockMode::Shared)
            .map(drop)
            .map_err(io::Error::from),
    ]
}

// Returns the results of listing the directory and operating on its entries.
#[cfg(unix)]
pub fn entry_results(dir: &PrivateDir) -> [io::Result<()>; 8] {
    [
        dir.names().map(drop),
        dir.names_with_leftovers().map(drop),
        dir.open_private_append("a").map(drop),
        dir.rename_new("a", "b").map_err(unpublished),
        dir.create_private_dir("sub"),
        dir.open_dir("sub").map(drop),
        dir.open_or_create_dir("sub").map(drop),
        dir.read_private_snapshot("a", 1).map(drop),
    ]
}

// Returns the I/O error of a write that failed before publication. Any other failure is returned
// whole, as `Other`.
pub fn unpublished(error: WriteError) -> io::Error {
    match error {
        WriteError::BeforePublish(error) => error,
        other => io::Error::other(other),
    }
}
