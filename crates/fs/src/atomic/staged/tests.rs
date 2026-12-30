use std::{fs, io::ErrorKind};

use tempfile::tempdir;

use super::*;
use crate::{create_private, replace_existing, write_file, write_private};

#[test]
fn a_document_removed_after_staging_is_recreated_with_its_original_permissions() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("report");
    create_private(&path, b"old").unwrap();
    let target = Target::open(&path).unwrap();
    let staged = stage(&target, b"new", &Publication::Preserve).unwrap();
    fs::remove_file(&path).unwrap();

    target.directory.replace(&staged.name, target.name).unwrap();
    staged.finish(false, Directory::sync).unwrap();
    assert_eq!(crate::read_private(&path, 3).unwrap(), b"new");
}

#[cfg(unix)]
#[test]
fn cleanup_failure_is_reported_after_syncing_the_published_name() {
    for synced in [Ok(()), Err(ErrorKind::Other)] {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state");
        let target = Target::open(&path).unwrap();
        let staged = stage(&target, b"new", &Publication::Create).unwrap();
        // Publish by a hard link, as `install_new` does when the file system cannot rename
        // without replacing.
        fs::hard_link(dir.path().join(&staged.name), &path).unwrap();
        // Make the unlink in finish fail without affecting the published name.
        target.directory.remove(&staged.name).unwrap();

        let mut sync_attempted = false;
        let result = staged.finish(true, |_| {
            sync_attempted = true;

            synced.map_err(io::Error::from)
        });

        assert!(sync_attempted);
        assert!(
            matches!(&result, Err(WriteError::AfterPublish(e)) if e.kind() == ErrorKind::NotFound),
            "sync {synced:?}: {result:?}"
        );
        assert_eq!(fs::read(path).unwrap(), b"new");
    }
}

#[cfg(unix)]
#[test]
fn a_file_published_by_a_hard_link_loses_its_temporary_name() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    let target = Target::open(&path).unwrap();
    let staged = stage(&target, b"new", &Publication::Create).unwrap();
    fs::hard_link(dir.path().join(&staged.name), &path).unwrap();

    staged.finish(true, Directory::sync).unwrap();
    assert_eq!(fs::read(path).unwrap(), b"new");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn another_caller_cannot_access_a_staged_file() {
    use crate::{FileLock, LockMode, read_private, read_private_snapshot};

    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    let target = Target::open(&path).unwrap();
    let staged = stage(&target, b"first", &Publication::Private).unwrap();
    let name = staged.name.to_str().unwrap();
    assert_eq!(name.len(), 12);
    assert!(name.starts_with('~') && name.ends_with(".KFS"));
    assert!(
        name[1..8]
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    );

    for other in [
        dir.path().join(name),
        dir.path().join(name.to_ascii_lowercase()),
    ] {
        for result in [
            write_private(&other, b"second"),
            create_private(&other, b"second"),
            write_file(&other, b"second"),
            replace_existing(&other, b"second"),
        ] {
            assert!(
                matches!(&result, Err(WriteError::BeforePublish(e)) if e.kind() == ErrorKind::InvalidInput),
                "{other:?}: {result:?}"
            );
        }

        for error in [
            read_private(&other, 10).unwrap_err(),
            read_private_snapshot(&other, 10).unwrap_err(),
            FileLock::acquire(&other, LockMode::Exclusive).unwrap_err(),
            FileLock::try_acquire(&other, LockMode::Exclusive)
                .unwrap_err()
                .into(),
            FileLock::acquire_existing(&other, LockMode::Shared).unwrap_err(),
        ] {
            assert_eq!(error.kind(), ErrorKind::InvalidInput, "{other:?}: {error}");
        }
    }

    target.directory.replace(&staged.name, target.name).unwrap();
    staged.finish(false, Directory::sync).unwrap();
    assert_eq!(fs::read(path).unwrap(), b"first");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
