use std::fs;

use tempfile::tempdir;

use super::*;
use crate::refusal;

#[test]
fn a_lock_file_that_disappears_is_not_reported_as_a_missing_file() {
    let dir = tempdir().unwrap();
    let directory = Directory::open(dir.path()).unwrap();

    let error = lock_failure(&directory, ErrorKind::NotFound.into());
    assert_eq!(error.kind(), ErrorKind::Other, "{error}");
    assert_eq!(refusal(&error), Some(Refusal::Changed), "{error}");

    let error = lock_failure(&directory, ErrorKind::PermissionDenied.into());
    assert_eq!(error.kind(), ErrorKind::PermissionDenied, "{error}");
}

#[test]
fn replaced_name_invalidates_the_lock_on_the_old_handle() {
    for keep_old in [true, false] {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.lock");
        let target = Target::open(&path).unwrap();
        let file = open_or_create_at(&target, Access::ExclusiveLock).unwrap();
        if keep_old {
            fs::rename(&path, dir.path().join("old")).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }

        let _replacement = FileLock::acquire(&path, LockMode::Exclusive).unwrap();
        let stale = FileLock::from_file(file, LockMode::Exclusive).unwrap();
        let error = stale.check_path(&target).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Other, "keep_old={keep_old}");
        assert_eq!(refusal(&error), Some(Refusal::Changed), "{error}");
    }
}
