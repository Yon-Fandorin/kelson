#[cfg(windows)]
use std::process::Command;
use std::{
    fs::{self, Permissions},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

use kelson_fs::{
    FileLock, LockMode, Refusal, WriteError, create_private, create_private_dir, private_metadata,
    read_private, refusal, write_private,
};
use tempfile::{TempDir, tempdir};

// Creates a private directory inside a temporary one, which removes it when dropped.
pub fn private_dir() -> io::Result<(TempDir, PathBuf)> {
    let root = tempdir()?;
    let dir = root.path().join("data");
    create_private_dir(&dir)?;

    Ok((root, dir))
}

// Checks for a refusal by this crate, which has no code from the system.
#[track_caller]
pub fn assert_refusal(result: io::Result<()>, reason: Refusal, message: &str) {
    assert!(
        matches!(&result, Err(e) if e.kind() == ErrorKind::PermissionDenied
            && e.raw_os_error().is_none()
            && refusal(e) == Some(reason)
            && e.to_string() == message),
        "{result:?}"
    );
}

// Returns the error of a write that failed before publication. Any other outcome becomes an error
// that no expected message matches.
pub fn unpublished(result: Result<(), WriteError>) -> io::Result<()> {
    match result {
        Err(WriteError::BeforePublish(error)) => Err(error),
        other => Err(io::Error::other(format!("{other:?}"))),
    }
}

#[cfg(windows)]
#[track_caller]
pub fn icacls(path: &Path, change: &[&str]) {
    let status = Command::new("icacls").arg(path).args(change).status();
    assert!(
        matches!(&status, Ok(status) if status.success()),
        "{change:?} {path:?}: {status:?}"
    );
}

#[track_caller]
pub fn assert_private_access_denied(path: &Path) {
    let case = with_permissions(path);
    for result in [
        private_metadata(path).map(drop),
        read_private(path, 64).map(drop),
        FileLock::try_acquire(path, LockMode::Exclusive)
            .map(drop)
            .map_err(io::Error::from),
    ] {
        assert!(
            matches!(&result, Err(e) if e.kind() == ErrorKind::PermissionDenied),
            "{case:?}: {result:?}"
        );
    }

    let result = write_private(path, b"lost");
    assert!(
        matches!(&result, Err(WriteError::BeforePublish(e)) if e.kind() == ErrorKind::PermissionDenied),
        "{case:?}: {result:?}"
    );

    // Exclusive creation never opens the existing file to inspect its permissions.
    let result = create_private(path, b"lost");
    assert!(
        matches!(result, Err(WriteError::AlreadyExists(_))),
        "{case:?}: {result:?}"
    );
}

// Returns the path with its permissions, which show which case of a loop failed.
fn with_permissions(path: &Path) -> (&Path, io::Result<Permissions>) {
    (
        path,
        fs::metadata(path).map(|metadata| metadata.permissions()),
    )
}
