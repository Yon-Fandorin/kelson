use std::{fs::OpenOptions, io::ErrorKind, os::windows::fs::OpenOptionsExt};

use tempfile::tempdir;
use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE};

use super::*;
use crate::{FileLock, LockMode, write_private};

#[test]
fn a_lock_opens_after_the_publisher_closes_its_delete_handle() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    write_private(&path, b"").unwrap();
    let mut publisher = Some(OpenOptions::new().access_mode(DELETE).open(&path).unwrap());
    let error = io::Error::from(FileLock::try_acquire(&path, LockMode::Shared).unwrap_err());
    assert_eq!(error.raw_os_error(), Some(ERROR_SHARING_VIOLATION as i32));

    let mut attempts = 0;
    let _file = open_after_rename(|| {
        attempts += 1;
        let result = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&path);
        // Close the conflicting handle only after the first attempt.
        drop(publisher.take());

        result
    })
    .unwrap();
    assert_eq!(attempts, 2);
}

#[test]
fn a_persistent_sharing_violation_is_reported_after_bounded_retries() {
    let mut attempts = 0;
    let error = open_after_rename(|| {
        attempts += 1;

        Err(io::Error::from_raw_os_error(ERROR_SHARING_VIOLATION as i32))
    })
    .unwrap_err();
    assert_eq!(attempts, 4);
    assert_eq!(error.raw_os_error(), Some(ERROR_SHARING_VIOLATION as i32));
}

#[test]
fn access_denied_is_not_retried() {
    let mut attempts = 0;
    let error = open_after_rename(|| {
        attempts += 1;

        Err(ErrorKind::PermissionDenied.into())
    })
    .unwrap_err();
    assert_eq!(attempts, 1);
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
}
