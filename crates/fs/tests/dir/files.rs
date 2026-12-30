use std::{
    fs,
    io::{ErrorKind, Write},
};

use kelson_fs::{LockMode, PrivateDir, Refusal, WriteError, refusal};

use super::support::{names, state};

#[test]
fn files_are_written_read_and_removed_by_name() {
    let (root, path) = state().unwrap();
    let error = PrivateDir::open(root.path().join("absent")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);

    let dir = PrivateDir::open(&path).unwrap();
    dir.create_private("a", "1").unwrap();
    assert!(matches!(
        dir.create_private("a", "2"),
        Err(WriteError::AlreadyExists(_))
    ));
    dir.write_private("a", "22").unwrap();
    assert_eq!(dir.read_private("a", 2).unwrap(), b"22");
    assert_eq!(
        dir.read_private("a", 1).unwrap_err().kind(),
        ErrorKind::FileTooLarge
    );
    assert_eq!(
        dir.read_private_if_exists("a", 2).unwrap().as_deref(),
        Some(&b"22"[..])
    );
    assert_eq!(
        dir.read_private_if_exists("a", 1).unwrap_err().kind(),
        ErrorKind::FileTooLarge
    );

    dir.remove_file("a").unwrap();
    assert_eq!(dir.read_private_if_exists("a", 2).unwrap(), None);
    dir.sync_all().unwrap();
    for error in [
        dir.read_private("a", 2).unwrap_err(),
        dir.remove_file("a").unwrap_err(),
    ] {
        assert_eq!(error.kind(), ErrorKind::NotFound);
    }

    assert!(names(&path).unwrap().is_empty());

    fs::create_dir(path.join("sub")).unwrap();
    assert!(dir.read_private("sub", 1).is_err());
    assert!(dir.write_private("sub", "1").is_err());
    assert!(dir.create_private("sub", "1").is_err());
    assert!(dir.lock("sub", LockMode::Shared).is_err());
    assert!(dir.remove_file("sub").is_err());
    assert!(path.join("sub").is_dir());
}

#[test]
fn a_file_is_appended_to_by_name() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();

    for record in ["one", "two"] {
        let mut log = dir.open_private_append("log").unwrap();
        log.write_all(record.as_bytes()).unwrap();
    }

    assert_eq!(dir.read_private("log", 64).unwrap(), b"onetwo");
    for name in ["~x.KFS", "a/b", ".."] {
        let error = dir.open_private_append(name).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput, "{name}: {error}");
    }

    assert_eq!(names(&path).unwrap(), ["log"]);
}

#[test]
fn a_removal_tells_whether_there_was_a_file() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    dir.write_private("a", "1").unwrap();
    fs::write(path.join("~LEFT.KFS"), "part").unwrap();

    for name in ["a", "~LEFT.KFS"] {
        assert!(dir.remove_file_if_exists(name).unwrap(), "{name}");
        assert!(!dir.remove_file_if_exists(name).unwrap(), "{name}");
    }

    assert!(names(&path).unwrap().is_empty());

    // Only a missing file is `false`.
    dir.create_private_dir("sub").unwrap();
    assert!(dir.remove_file_if_exists("sub").is_err());
    assert!(path.join("sub").is_dir());
}

#[test]
fn a_snapshot_gives_the_metadata_of_what_was_read() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    dir.write_private("a", "123").unwrap();

    let (metadata, bytes) = dir.read_private_snapshot("a", 3).unwrap();
    assert_eq!((metadata.len(), bytes.as_slice()), (3, b"123".as_slice()));
    let (optional, contents) = dir
        .read_private_snapshot_if_exists("a", 3)
        .unwrap()
        .unwrap();
    assert_eq!((optional.len(), contents), (metadata.len(), bytes));

    let missing = dir.read_private_snapshot("absent", 3).unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound);
    assert_eq!(refusal(&missing), None);
    assert!(
        dir.read_private_snapshot_if_exists("absent", 3)
            .unwrap()
            .is_none()
    );

    for (name, limit, kind, reason) in [
        ("a", 2, ErrorKind::FileTooLarge, Some(Refusal::SizeLimit)),
        (
            "~x.KFS",
            3,
            ErrorKind::InvalidInput,
            Some(Refusal::InvalidName),
        ),
    ] {
        for error in [
            dir.read_private_snapshot(name, limit).unwrap_err(),
            dir.read_private_snapshot_if_exists(name, limit)
                .unwrap_err(),
        ] {
            assert_eq!(error.kind(), kind, "{name}: {error}");
            assert_eq!(refusal(&error), reason, "{name}: {error}");
        }
    }
}

#[cfg(unix)]
#[test]
fn a_symlink_is_refused_and_only_the_link_is_removed() {
    use std::os::unix::fs::symlink;

    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    dir.write_private("a", "1").unwrap();
    symlink("a", path.join("link")).unwrap();

    assert_refused(&dir, "link");
    dir.remove_file("link").unwrap();

    assert_eq!(names(&path).unwrap(), ["a"]);
    assert_eq!(dir.read_private("a", 1).unwrap(), b"1");
}

#[cfg(target_os = "linux")]
#[test]
fn a_fifo_is_refused_and_can_be_removed() {
    use rustix::fs::{Mode, mkfifoat};

    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    mkfifoat(&dir, "pipe", Mode::RUSR | Mode::WUSR).unwrap();

    assert_refused(&dir, "pipe");
    dir.remove_file("pipe").unwrap();

    assert!(names(&path).unwrap().is_empty());
}

// Reading, writing and trying to lock the entry fail.
#[cfg(unix)]
#[track_caller]
fn assert_refused(dir: &PrivateDir, name: &str) {
    assert!(dir.read_private(name, 1).is_err(), "{name}");
    assert!(dir.write_private(name, "2").is_err(), "{name}");
    assert!(dir.try_lock(name, LockMode::Shared).is_err(), "{name}");
    assert!(dir.try_lock(name, LockMode::Exclusive).is_err(), "{name}");
}
