use std::{ffi::OsStr, fs, io::ErrorKind};

use tempfile::tempdir;

use super::*;

#[test]
fn directory_sync_failure_keeps_the_published_file() {
    for (case, publication) in [
        ("private", Publication::Private),
        ("create", Publication::Create),
        ("document", Publication::CreateDocument),
        ("preserve", Publication::Preserve),
    ] {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state");
        if matches!(publication, Publication::Private | Publication::Preserve) {
            create_private(&path, b"old").unwrap();
        }

        let target = Target::open(&path).unwrap();
        let result = publish(&target, b"new", publication, |_| {
            Err(ErrorKind::Other.into())
        });

        assert!(
            matches!(result, Err(WriteError::AfterPublish(_))),
            "{case}: {result:?}"
        );
        assert_eq!(fs::read(&path).unwrap(), b"new", "{case}");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "{case}");
    }
}

#[test]
fn a_first_write_rechecks_the_permissions_of_a_competing_creation() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("report");
    let target = Target::open(&path).unwrap();

    write_document(|mode| {
        if matches!(mode, Publication::CreateDocument) {
            create_private(&path, b"first").unwrap();
        }

        publish(&target, b"second", mode, Directory::sync)
    })
    .unwrap();

    assert_eq!(crate::read_private(&path, 6).unwrap(), b"second");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_competing_creation_removed_before_the_retry_stays_missing() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("report");
    let target = Target::open(&path).unwrap();
    let mut attempts = 0;
    let result = write_document(|mode| {
        attempts += 1;
        match attempts {
            1 => {},
            2 => create_private(&path, b"first").unwrap(),
            3 => fs::remove_file(&path).unwrap(),
            _ => panic!("retried more than once"),
        }

        publish(&target, b"second", mode, Directory::sync)
    });

    assert_eq!(attempts, 3);
    assert!(matches!(result, Err(WriteError::BeforePublish(e)) if e.kind() == ErrorKind::NotFound));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_failed_rename_is_reported_before_publication() {
    let dir = tempdir().unwrap();
    // A name in a missing directory lets staging succeed and makes only the rename fail.
    let target = Target {
        directory: Directory::open(dir.path()).unwrap(),
        name: OsStr::new("missing/state"),
    };

    let result = publish(&target, b"new", Publication::Private, Directory::sync);
    assert!(
        matches!(&result, Err(WriteError::BeforePublish(e)) if e.kind() == ErrorKind::NotFound),
        "{result:?}"
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_rename_that_cannot_be_synced_is_reported_as_published() {
    let dir = tempdir().unwrap();
    let [from, to] = ["from", "to"].map(|name| dir.path().join(name));
    create_private(&from, b"data").unwrap();

    let result = rename_new(
        &Target::open(&from).unwrap(),
        &Target::open(&to).unwrap(),
        |_| Err(ErrorKind::Other.into()),
    );
    assert!(
        matches!(result, Err(WriteError::AfterPublish(_))),
        "{result:?}"
    );
    assert_eq!(fs::read(&to).unwrap(), b"data");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn publication_stays_in_the_open_directory_after_a_parent_rename() {
    let root = tempdir().unwrap();
    let parent = root.path().join("parent");
    let moved = root.path().join("moved");
    fs::create_dir(&parent).unwrap();
    let path = parent.join("state");
    let target = Target::open(&path).unwrap();
    fs::rename(&parent, &moved).unwrap();
    fs::create_dir(&parent).unwrap();

    publish(&target, b"data", Publication::Create, Directory::sync).unwrap();
    publish(&target, b"new", Publication::Private, Directory::sync).unwrap();
    assert_eq!(fs::read(moved.join("state")).unwrap(), b"new");
    assert_eq!(fs::read_dir(&moved).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
}

#[cfg(target_os = "macos")]
#[test]
fn a_write_by_path_fails_after_its_directory_moved() {
    let root = tempdir().unwrap();
    let parent = root.path().join("parent");
    let moved = root.path().join("moved");
    fs::create_dir(&parent).unwrap();
    let path = parent.join("state");
    write_private(&path, b"old").unwrap();
    let target = Target::open(&path).unwrap();
    fs::rename(&parent, &moved).unwrap();

    // The new file's ACL is changed by path, which no longer leads to it.
    let result = publish(&target, b"new", Publication::Private, Directory::sync);
    assert!(
        matches!(&result, Err(WriteError::BeforePublish(e)) if e.kind() == ErrorKind::NotFound),
        "{result:?}"
    );
    assert_eq!(fs::read(moved.join("state")).unwrap(), b"old");
    assert_eq!(fs::read_dir(&moved).unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn parent_cannot_be_renamed_during_publication() {
    let root = tempdir().unwrap();
    let parent = root.path().join("parent");
    let moved = root.path().join("moved");
    fs::create_dir(&parent).unwrap();
    let path = parent.join("state");
    let target = Target::open(&path).unwrap();

    assert!(fs::rename(&parent, &moved).is_err());
    publish(&target, b"data", Publication::Create, Directory::sync).unwrap();
    drop(target);
    fs::rename(&parent, &moved).unwrap();
    assert_eq!(fs::read(moved.join("state")).unwrap(), b"data");
}
