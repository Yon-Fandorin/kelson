use std::{fs, path::PathBuf};
#[cfg(unix)]
use std::{
    fs::Metadata,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
    thread,
    time::{Duration, Instant, SystemTime},
};

use tempfile::{TempDir, tempdir};

use super::*;
use crate::write_private;

#[test]
fn a_file_replaced_before_its_checks_gives_way_to_the_new_one() {
    let (_dir, path) = file(b"old").unwrap();
    let target = Target::open(&path).unwrap();
    let mut opens = 0;
    // Replaces the file between the first open and the first look at it.
    let open = || {
        let file = target.directory.open_file(target.name, Access::Read)?;
        opens += 1;
        if opens == 1 {
            write_private(&path, b"newer").unwrap();
        }

        Ok(file)
    };

    let (_, metadata) = target
        .use_current(open, OpenedFile::single_link_metadata)
        .unwrap();
    assert_eq!(metadata.len(), 5);
    assert_eq!(opens, 2);
}

#[test]
fn a_file_replaced_during_its_first_check_exists_as_the_new_one() {
    let (_dir, path) = file(b"old").unwrap();
    let target = Target::open(&path).unwrap();
    let mut calls = 0;

    let found = target.use_if_exists(Access::Read, |opened| {
        calls += 1;
        if calls > 1 {
            return Ok(opened.metadata.len());
        }

        write_private(&path, b"newer").unwrap();

        Err(ErrorKind::InvalidData.into())
    });

    assert_eq!(found.unwrap().map(|(_, length)| length), Some(5));
    assert_eq!(calls, 2);
}

#[test]
fn a_file_removed_during_its_first_check_does_not_exist() {
    let (_dir, path) = file(b"old").unwrap();
    let target = Target::open(&path).unwrap();

    let found: io::Result<Option<(OpenedFile, ())>> = target.use_if_exists(Access::Read, |_| {
        fs::remove_file(&path)?;

        Err(ErrorKind::InvalidData.into())
    });

    assert!(found.unwrap().is_none());
}

// This happens when `create_private` removes the temporary name of a new file during a read.
#[cfg(unix)]
#[test]
fn a_link_removed_during_the_work_gives_the_file_another_try() {
    let (dir, path) = file(b"old").unwrap();
    let temporary = dir.path().join("temporary");
    fs::hard_link(&path, &temporary).unwrap();
    let target = Target::open(&path).unwrap();
    let mut calls = 0;

    let result = target.with_private(Access::Read, |_| {
        calls += 1;
        if calls > 1 {
            return Ok(());
        }

        fs::remove_file(&temporary)?;

        Err(ErrorKind::InvalidData.into())
    });

    result.unwrap();
    assert_eq!(calls, 2);
}

// Removing a name can lower the link count before the file is opened and update its change
// time afterward.
#[cfg(unix)]
#[test]
fn a_new_change_time_alone_gives_the_file_another_try() {
    let (_dir, path) = file(b"old").unwrap();
    let target = Target::open(&path).unwrap();
    let mut calls = 0;

    let result = target.with_private(Access::Read, |opened| {
        calls += 1;
        if calls > 1 {
            return Ok(());
        }

        move_change_time(&path, &opened.metadata)?;

        Err(ErrorKind::InvalidData.into())
    });

    result.unwrap();
    assert_eq!(calls, 2);
}

#[cfg(unix)]
#[test]
fn a_change_of_the_modification_time_or_the_mode_is_reported_at_once() {
    let changes: [fn(&Path) -> io::Result<()>; 2] = [
        |path| {
            let file = File::options().write(true).open(path)?;

            file.set_modified(SystemTime::UNIX_EPOCH)
        },
        |path| fs::set_permissions(path, fs::Permissions::from_mode(0o400)),
    ];

    for change in changes {
        let (_dir, path) = file(b"old").unwrap();
        let target = Target::open(&path).unwrap();
        let mut calls = 0;

        let result: io::Result<()> = target.with_private(Access::Read, |_| {
            calls += 1;
            change(&path)?;

            Err(ErrorKind::InvalidData.into())
        });

        assert_eq!(result.unwrap_err().kind(), ErrorKind::InvalidData);
        assert_eq!(calls, 1);
    }
}

#[test]
fn a_file_removed_during_the_work_is_not_found() {
    let (_dir, path) = file(b"old").unwrap();
    let target = Target::open(&path).unwrap();

    let result: io::Result<()> = target.with_private(Access::Read, |_| {
        fs::remove_file(&path)?;

        Err(ErrorKind::InvalidData.into())
    });

    assert_eq!(result.unwrap_err().kind(), ErrorKind::NotFound);
}

#[test]
fn a_failure_of_the_file_that_keeps_the_name_is_reported_at_once() {
    let (_dir, path) = file(b"old").unwrap();
    let target = Target::open(&path).unwrap();
    let mut calls = 0;

    let result: io::Result<()> = target.with_private(Access::Read, |_| {
        calls += 1;

        Err(ErrorKind::InvalidData.into())
    });

    assert_eq!(result.unwrap_err().kind(), ErrorKind::InvalidData);
    assert_eq!(calls, 1);
}

#[test]
fn a_name_that_keeps_changing_ends_in_the_last_failure() {
    let (_dir, path) = file(b"old").unwrap();
    let target = Target::open(&path).unwrap();
    let mut calls = 0;

    let result: io::Result<()> = target.with_private(Access::Read, |_| {
        calls += 1;
        write_private(&path, b"again").map_err(io::Error::other)?;

        Err(ErrorKind::InvalidData.into())
    });

    assert_eq!(result.unwrap_err().kind(), ErrorKind::InvalidData);
    assert_eq!(calls, REPLACED_ATTEMPTS);
}

// Sets the permissions that the file already has, which changes nothing but the change time,
// until the clock of the file system has moved.
#[cfg(unix)]
fn move_change_time(path: &Path, before: &Metadata) -> io::Result<()> {
    let started = Instant::now();
    loop {
        fs::set_permissions(path, before.permissions())?;
        let now = fs::metadata(path)?;
        if (now.ctime(), now.ctime_nsec()) != (before.ctime(), before.ctime_nsec()) {
            return Ok(());
        }

        if started.elapsed() > Duration::from_secs(10) {
            return Err(io::Error::other("the change time did not move"));
        }

        thread::sleep(Duration::from_millis(1));
    }
}

// Creates a private file in a temporary directory, which removes it when dropped.
fn file(bytes: &[u8]) -> io::Result<(TempDir, PathBuf)> {
    let dir = tempdir()?;
    let path = dir.path().join("state");
    write_private(&path, bytes).map_err(io::Error::other)?;

    Ok((dir, path))
}
