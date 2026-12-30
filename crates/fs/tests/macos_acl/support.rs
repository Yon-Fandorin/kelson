use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    process::Command,
};

use exacl::{AclEntry, getfacl};
use kelson_fs::{WriteError, create_private_dir};
use tempfile::TempDir;

// Creates a private directory inside a temporary one, which removes it when dropped.
pub fn private_dir() -> io::Result<(TempDir, PathBuf)> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("data");
    create_private_dir(&dir)?;

    Ok((root, dir))
}

// Removes every ACL under a directory when dropped, so that an entry that denies deletion cannot
// leave the temporary directory behind.
pub struct ClearAcls(pub PathBuf);

impl Drop for ClearAcls {
    fn drop(&mut self) {
        let _ = Command::new("chmod")
            .args(["-R", "-N"])
            .arg(&self.0)
            .status();
    }
}

// Runs `chmod` to change the ACL of `path`.
#[track_caller]
pub fn chmod(path: &Path, change: &[&str]) {
    let status = Command::new("chmod").args(change).arg(path).status();
    assert!(
        matches!(&status, Ok(status) if status.success()),
        "{change:?} {path:?}: {status:?}"
    );
}

pub fn acl(path: &Path) -> io::Result<Vec<AclEntry>> {
    getfacl(path, None)
}

// Returns the names of the entries in a directory, in order.
pub fn names(dir: &Path) -> io::Result<Vec<String>> {
    let mut names = fs::read_dir(dir)?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort();

    Ok(names)
}

// Checks for a denial with a system error code and no file path in the message.
#[track_caller]
pub fn assert_system_denial(result: io::Result<()>) {
    assert!(
        matches!(&result, Err(e) if e.kind() == ErrorKind::PermissionDenied
            && e.raw_os_error().is_some()
            && !e.to_string().contains('/')),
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

// Checks that the inherited ACL still has entries and that all of them deny access.
#[track_caller]
pub fn assert_denials_only(path: &Path) {
    let entries = acl(path);
    assert!(
        matches!(&entries, Ok(entries)
            if !entries.is_empty() && entries.iter().all(|entry| !entry.allow)),
        "{path:?}: {entries:?}"
    );
}
