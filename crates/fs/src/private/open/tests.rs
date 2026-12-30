#[cfg(unix)]
use std::{fs::Permissions, os::unix::fs::PermissionsExt};
use std::{
    fs::{self, TryLockError},
    io::Write,
};

use tempfile::tempdir;

use super::*;
use crate::{FileLock, LockMode, platform::make_staged, write_private};

#[test]
fn a_file_that_another_call_publishes_first_is_opened() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("events");
    let target = Target::open(&path).unwrap();

    let file = open_or_create_by(&target, Access::Append, |target| {
        create_at(target, b"first").unwrap();

        create_at(target, &[])
    })
    .unwrap();

    assert_eq!(file.metadata().unwrap().len(), 5);
}

// The holder of an exclusive lock may remove leftover temporary files. That can take the one of
// a call that is still creating the lock file, before the file has its name.
#[test]
fn a_creation_that_loses_its_temporary_file_opens_the_file_that_is_there() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    let target = Target::open(&path).unwrap();
    let mut holder = None;

    let file = open_or_create_by(&target, Access::ExclusiveLock, |target| {
        // Make the temporary file as `create_at` does.
        let (temporary, file) = make_staged(target.directory.name_base(), |name| {
            target.directory.create(name)
        })
        .unwrap();
        drop(file);

        // Another caller creates the file, locks it and removes what looks left over.
        holder = Some(FileLock::try_acquire(&path, LockMode::Exclusive).unwrap());
        fs::remove_file(dir.path().join(&temporary)).unwrap();

        // This call goes on to give its temporary file the name.
        let error = target
            .directory
            .install_new(&temporary, target.name)
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotFound, "{error}");

        Err(WriteError::BeforePublish(error))
    })
    .unwrap();

    let contended = FileLock::try_from_file(file, LockMode::Exclusive);
    assert!(
        matches!(contended, Err(TryLockError::WouldBlock)),
        "{contended:?}"
    );
}

#[test]
fn a_failed_creation_reports_its_error_when_there_is_still_no_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    let target = Target::open(&path).unwrap();

    let error = open_or_create_by(&target, Access::ExclusiveLock, |_| {
        Err(WriteError::BeforePublish(ErrorKind::StorageFull.into()))
    })
    .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::StorageFull, "{error}");
}

#[test]
fn a_file_found_after_a_failed_creation_is_appended_to() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("events");
    let target = Target::open(&path).unwrap();

    let mut log = open_or_create_by(&target, Access::Append, |_| {
        // Another call creates the file and writes to it before this one fails.
        write_private(&path, b"first,").unwrap();

        Err(WriteError::BeforePublish(ErrorKind::NotFound.into()))
    })
    .unwrap();
    log.write_all(b"second").unwrap();

    assert_eq!(fs::read(&path).unwrap(), b"first,second");
}

#[test]
fn a_file_found_after_a_failed_creation_is_still_checked() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    let target = Target::open(&path).unwrap();

    let error = open_or_create_by(&target, Access::ExclusiveLock, |_| {
        // A file that is not private: by its mode on Unix, by its inherited DACL on Windows.
        fs::write(&path, b"").unwrap();
        #[cfg(unix)]
        fs::set_permissions(&path, Permissions::from_mode(0o640)).unwrap();

        Err(WriteError::BeforePublish(ErrorKind::StorageFull.into()))
    })
    .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::PermissionDenied, "{error}");
}

// A name that was not synced can be gone after a crash, also when the file is there now.
#[test]
fn a_file_whose_name_was_not_synced_is_not_opened() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    let target = Target::open(&path).unwrap();

    let error = open_or_create_by(&target, Access::ExclusiveLock, |target| {
        create_at(target, &[]).unwrap();

        Err(WriteError::AfterPublish(ErrorKind::StorageFull.into()))
    })
    .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::StorageFull, "{error}");
}
