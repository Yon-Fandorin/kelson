use std::{
    fs,
    io::{Seek, Write},
    time::{Duration, UNIX_EPOCH},
};
#[cfg(unix)]
use std::{os::unix::fs::MetadataExt, thread, time::Instant};
#[cfg(windows)]
use std::{os::windows::fs::MetadataExt, process::Command};

use tempfile::{tempdir, tempfile};

use super::*;
use crate::{refusal, write_private};

#[test]
fn replacing_the_path_after_open_cannot_mix_two_snapshots() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    write_private(&path, b"old").unwrap();
    let target = Target::open(&path).unwrap();
    let opened = target.open_private(Access::Read).unwrap();
    write_private(&path, b"new").unwrap();

    // On Unix the unlink may change the old inode's change time.
    match read_snapshot(&opened.file, &opened.metadata, 3) {
        Ok((_, bytes)) => assert_eq!(bytes, b"old"),
        Err(error) => assert_eq!(error.kind(), ErrorKind::InvalidData),
    }

    assert_eq!(read_private(&path, 3).unwrap(), b"new");
}

#[test]
fn a_change_in_place_is_reported_without_opening_the_file_again() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    write_private(&path, b"old").unwrap();
    let target = Target::open(&path).unwrap();
    let mut attempts = 0;

    let error = target
        .with_private(Access::Read, |opened| {
            attempts += 1;
            fs::write(&path, b"longer")?;

            read_snapshot(&opened.file, &opened.metadata, 64)
        })
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert_eq!(refusal(&error), Some(Refusal::Changed));
    assert_eq!(attempts, 1);
}

#[test]
fn a_changed_timestamp_invalidates_a_snapshot_of_the_same_length() {
    let mut file = tempfile().unwrap();
    file.write_all(b"same length").unwrap();
    file.rewind().unwrap();
    let before = file.metadata().unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(946_684_800))
        .unwrap();
    assert_ne!(
        before.modified().unwrap(),
        file.metadata().unwrap().modified().unwrap()
    );

    let error = read_snapshot(&file, &before, 64).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
}

#[cfg(unix)]
#[test]
fn a_rewrite_that_restores_the_modification_time_invalidates_a_snapshot() {
    const TIMESTAMP_TIMEOUT: Duration = Duration::from_secs(10);

    let mut file = tempfile().unwrap();
    file.write_all(b"same length").unwrap();
    file.rewind().unwrap();
    let before = file.metadata().unwrap();

    // The change time has a coarse resolution, so rewrite until it moves.
    let started = Instant::now();
    let after = loop {
        file.write_all(b"new content").unwrap();
        file.rewind().unwrap();
        file.set_modified(before.modified().unwrap()).unwrap();
        let after = file.metadata().unwrap();
        if (after.ctime(), after.ctime_nsec()) != (before.ctime(), before.ctime_nsec()) {
            break after;
        }

        assert!(
            started.elapsed() < TIMESTAMP_TIMEOUT,
            "the change time did not move"
        );
        thread::sleep(Duration::from_millis(1));
    };

    // Only the change time tells the two versions apart.
    assert_eq!(after.len(), before.len());
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());

    let error = read_snapshot(&file, &before, 64).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
}

// This happens when `rename_new` clears the file attributes before the move and restores them
// afterward.
#[cfg(windows)]
#[test]
fn a_change_of_the_attributes_alone_keeps_a_snapshot() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    fs::write(&path, b"data").unwrap();
    let file = File::open(&path).unwrap();
    let before = file.metadata().unwrap();
    let status = Command::new("attrib")
        .arg("+H")
        .arg(&path)
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
    assert_ne!(
        before.file_attributes(),
        file.metadata().unwrap().file_attributes()
    );

    let (_, bytes) = read_snapshot(&file, &before, 4).unwrap();
    assert_eq!(bytes, b"data");
}

#[test]
fn growth_after_the_metadata_check_is_bounded_and_detected() {
    for (limit, expected, reason) in [
        (2, ErrorKind::FileTooLarge, Refusal::SizeLimit),
        (8, ErrorKind::InvalidData, Refusal::Changed),
    ] {
        let mut file = tempfile().unwrap();
        let before = file.metadata().unwrap();
        file.write_all(b"grew").unwrap();
        file.rewind().unwrap();
        let mut cursor = file.try_clone().unwrap();

        let error = read_snapshot(&file, &before, limit).unwrap_err();
        assert_eq!(error.kind(), expected);
        assert_eq!(refusal(&error), Some(reason));
        assert_eq!(cursor.stream_position().unwrap(), (limit + 1).min(4));
    }
}
