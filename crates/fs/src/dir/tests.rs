use std::{fs, path::PathBuf};

use tempfile::{TempDir, tempdir};

use super::*;
use crate::create_private_dir;

#[cfg(unix)]
#[test]
fn a_directory_deleted_during_a_call_is_not_reported_as_a_missing_file() {
    let (_root, path, dir) = held().unwrap();
    let target = Target::new(&dir.directory, OsStr::new("a")).unwrap();

    let error = dir
        .run_checked(|| {
            fs::remove_dir(&path)?;

            read_at(&target, 1)
        })
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other, "{error}");
}

#[cfg(unix)]
#[test]
fn a_directory_deleted_during_a_write_is_not_reported_as_a_missing_file() {
    let (_root, path, dir) = held().unwrap();

    let result = dir.write_checked(OsStr::new("a"), |target| {
        fs::remove_dir(&path).map_err(WriteError::BeforePublish)?;

        write_at(target, b"1")
    });

    assert!(
        matches!(&result, Err(WriteError::BeforePublish(error)) if error.kind() == ErrorKind::Other),
        "{result:?}"
    );
}

#[test]
fn a_new_subdirectory_and_an_existing_one_are_synced() {
    let (_root, path, dir) = held().unwrap();
    let mut syncs = 0;

    // The first call creates `sub`, and the second one finds it there.
    for _ in 0..2 {
        dir.open_or_create_dir_by(OsStr::new("sub"), |_| {
            // The name is there to be flushed.
            assert!(path.join("sub").is_dir());
            syncs += 1;

            Ok(())
        })
        .unwrap();
    }

    assert_eq!(syncs, 2);
}

#[test]
fn a_failure_to_sync_a_subdirectory_name_is_reported() {
    let (_root, _path, dir) = held().unwrap();

    for _ in 0..2 {
        let error = dir
            .open_or_create_dir_by(OsStr::new("sub"), |_| Err(ErrorKind::StorageFull.into()))
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::StorageFull, "{error}");
    }
}

#[test]
fn a_subdirectory_removed_before_it_is_opened_is_not_created_again() {
    let (_root, path, dir) = held().unwrap();

    let error = dir
        .open_or_create_dir_by(OsStr::new("sub"), |_| fs::remove_dir(path.join("sub")))
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::NotFound, "{error}");
    assert!(!path.join("sub").exists());
}

#[cfg(unix)]
#[test]
fn a_directory_deleted_while_leftovers_are_removed_is_an_error() {
    let (_root, path, dir) = held().unwrap();
    fs::write(path.join("~A.KFS"), "").unwrap();

    let error = dir
        .remove_leftovers_by(
            |name| {
                fs::remove_file(path.join(name))?;
                fs::remove_dir(&path)?;

                dir.directory.remove_entry(name)
            },
            Directory::sync,
        )
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Other, "{error}");
}

#[test]
fn a_leftover_that_cannot_be_removed_stops_neither_the_others_nor_the_sync() {
    let (_root, path, dir) = held().unwrap();
    for name in ["~A.KFS", "~B.KFS", "~C.KFS"] {
        fs::write(path.join(name), "").unwrap();
    }

    let mut tried = Vec::new();
    let mut syncs = 0;

    // The first two removals fail, and so does the sync.
    let error = dir
        .remove_leftovers_by(
            |name| {
                tried.push(name.to_owned());

                match tried.len() {
                    1 => Err(ErrorKind::ResourceBusy.into()),
                    2 => Err(ErrorKind::PermissionDenied.into()),
                    _ => dir.directory.remove_entry(name),
                }
            },
            |_| {
                syncs += 1;

                Err(ErrorKind::StorageFull.into())
            },
        )
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::ResourceBusy, "{error}");
    assert_eq!(syncs, 1);
    let left: Vec<_> = tried.iter().map(|name| path.join(name).exists()).collect();
    assert_eq!(left, [true, true, false]);
}

#[test]
fn a_failure_to_sync_after_the_removals_is_reported() {
    let (_root, path, dir) = held().unwrap();
    fs::write(path.join("~A.KFS"), "").unwrap();

    let error = dir
        .remove_leftovers_by(
            |name| dir.directory.remove_entry(name),
            |_| Err(ErrorKind::StorageFull.into()),
        )
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::StorageFull, "{error}");
}

#[test]
fn a_leftover_that_is_gone_meanwhile_is_no_error_and_nothing_is_synced() {
    let (_root, path, dir) = held().unwrap();

    // There is nothing to remove, and then someone else removes what was listed.
    dir.remove_leftovers_by(
        |name| dir.directory.remove_entry(name),
        |_| panic!("synced without a removal"),
    )
    .unwrap();
    fs::write(path.join("~A.KFS"), "").unwrap();
    dir.remove_leftovers_by(
        |name| {
            dir.directory.remove_entry(name)?;

            dir.directory.remove_entry(name)
        },
        |_| panic!("synced without a removal of its own"),
    )
    .unwrap();

    assert!(!path.join("~A.KFS").exists());
}

// Holds a new private directory inside a temporary one, which removes it when dropped.
fn held() -> io::Result<(TempDir, PathBuf, PrivateDir)> {
    let root = tempdir()?;
    let path = root.path().join("state");
    create_private_dir(&path)?;
    let dir = PrivateDir::open(&path)?;

    Ok((root, path, dir))
}
