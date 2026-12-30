use std::{
    fs,
    io::{ErrorKind, Read, Seek, Write},
    path::PathBuf,
    sync::Barrier,
    thread,
};
#[cfg(windows)]
use std::{fs::File, os::windows::fs::symlink_file};
#[cfg(unix)]
use std::{
    fs::Permissions,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use kelson_fs::{
    FileLock, LockMode, open_private_append, private_metadata, read_private, write_private,
};
#[cfg(unix)]
use tempfile::tempdir;
#[cfg(windows)]
use windows_sys::Win32::Foundation::ERROR_PRIVILEGE_NOT_HELD;

#[cfg(windows)]
use super::support::icacls;
use super::support::private_dir;

#[test]
fn appending_creates_a_private_file_and_writes_only_at_its_end() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("log");

    let mut log = open_private_append(&path).unwrap();
    let metadata = private_metadata(&path).unwrap();
    assert_eq!(metadata.len(), 0);
    #[cfg(unix)]
    assert_eq!(metadata.mode() & 0o7777, 0o600);
    log.write_all(b"one").unwrap();
    drop(log);

    // Opening it again keeps what it holds, and a seek does not move the writes.
    let mut log = open_private_append(&path).unwrap();
    log.write_all(b"two").unwrap();
    log.rewind().unwrap();
    log.write_all(b"three").unwrap();
    assert_eq!(read_private(&path, 64).unwrap(), b"onetwothree");

    log.rewind().unwrap();
    let mut held = Vec::new();
    log.read_to_end(&mut held).unwrap();
    assert_eq!(held, b"onetwothree");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

    // The handle can be locked, also on Windows.
    let guard = FileLock::try_from_file(log, LockMode::Exclusive).unwrap();
    drop(guard);
}

#[test]
fn appenders_that_create_the_file_together_keep_both_records() {
    // The appenders have to overlap to race, so try many new files.
    const ROUNDS: usize = 50;

    let (_root, dir) = private_dir().unwrap();

    for round in 0..ROUNDS {
        let path = dir.join(format!("log-{round}"));
        let start = Barrier::new(2);
        thread::scope(|scope| {
            for record in [b"a", b"b"] {
                let (path, start) = (&path, &start);
                scope.spawn(move || {
                    start.wait();
                    let mut log = open_private_append(path).unwrap();
                    log.write_all(record).unwrap();
                });
            }
        });

        let mut held = read_private(&path, 8).unwrap();
        held.sort_unstable();
        assert_eq!(held, b"ab", "round {round}");
    }
}

// Only a removal between the creation and the opening of the file shows this, so try for a while.
#[cfg(unix)]
#[test]
fn a_file_removed_while_it_is_opened_to_append_is_not_reported_as_missing() {
    const RACE_TIME: Duration = Duration::from_secs(1);

    let dir = tempdir().unwrap();
    let path = dir.path().join("log");
    let stop = AtomicBool::new(false);

    let missing = thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                let _ = fs::remove_file(&path);
            }
        });

        let mut missing = None;
        let started = Instant::now();
        while missing.is_none() && started.elapsed() < RACE_TIME {
            missing = open_private_append(&path)
                .err()
                .filter(|error| error.kind() == ErrorKind::NotFound);
        }

        stop.store(true, Ordering::Relaxed);

        missing
    });

    assert!(missing.is_none(), "{missing:?}");
}

#[test]
fn appending_refuses_what_is_not_a_private_regular_file() {
    let (root, dir) = private_dir().unwrap();
    let kind = |path: PathBuf| open_private_append(path).map(drop).map_err(|e| e.kind());

    assert_eq!(kind(dir.join("~x.KFS")), Err(ErrorKind::InvalidInput));
    assert_eq!(
        kind(root.path().join("absent/log")),
        Err(ErrorKind::NotFound)
    );
    fs::create_dir(dir.join("sub")).unwrap();
    assert!(kind(dir.join("sub")).is_err());

    let target = dir.join("target");
    write_private(&target, b"kept").unwrap();
    #[cfg(unix)]
    {
        symlink(&target, dir.join("link")).unwrap();
        assert!(kind(dir.join("link")).is_err());
        symlink(dir.join("nowhere"), dir.join("dangling")).unwrap();
        assert!(kind(dir.join("dangling")).is_err());
        assert!(!dir.join("nowhere").exists());

        fs::set_permissions(&target, Permissions::from_mode(0o640)).unwrap();
        assert_eq!(kind(target.clone()), Err(ErrorKind::PermissionDenied));
        fs::set_permissions(&target, Permissions::from_mode(0o600)).unwrap();
    }

    #[cfg(windows)]
    {
        match symlink_file(&target, dir.join("link")) {
            Err(error) if error.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD as i32) => {
                eprintln!("skipping the link check without Windows symlink privileges");
            },
            result => {
                result.unwrap();
                assert!(kind(dir.join("link")).is_err());
            },
        }

        icacls(&target, &["/grant", "*S-1-1-0:R"]);
        assert_eq!(kind(target.clone()), Err(ErrorKind::PermissionDenied));
        icacls(&target, &["/remove:g", "*S-1-1-0"]);
    }

    assert_eq!(read_private(&target, 4).unwrap(), b"kept");
}

#[cfg(target_os = "linux")]
#[test]
fn appending_to_a_fifo_fails_without_waiting_for_a_reader() {
    use rustix::fs::{CWD, Mode, mkfifoat};

    let (_root, dir) = private_dir().unwrap();
    let pipe = dir.join("pipe");
    mkfifoat(CWD, &pipe, Mode::RUSR | Mode::WUSR).unwrap();

    let error = open_private_append(&pipe).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput, "{error}");
}

#[test]
fn a_failed_record_can_be_cut_off() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("log");
    let mut log = open_private_append(&path).unwrap();
    log.write_all(b"kept").unwrap();
    let length = log.metadata().unwrap().len();
    log.write_all(b"torn").unwrap();

    #[cfg(unix)]
    log.set_len(length).unwrap();
    // The Windows handle may only append, so another one cuts the tail off.
    #[cfg(windows)]
    {
        assert_eq!(
            log.set_len(length).unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
        let cutter = File::options().write(true).open(&path).unwrap();
        cutter.set_len(length).unwrap();
    }

    log.write_all(b"next").unwrap();
    assert_eq!(read_private(&path, 64).unwrap(), b"keptnext");
}

#[test]
fn an_open_log_stays_with_its_file_when_that_is_renamed() {
    let (_root, dir) = private_dir().unwrap();
    let [current, archive] = ["log", "log.1"].map(|name| dir.join(name));
    let mut old = open_private_append(&current).unwrap();
    old.write_all(b"one").unwrap();

    fs::rename(&current, &archive).unwrap();
    old.write_all(b"two").unwrap();
    open_private_append(&current)
        .unwrap()
        .write_all(b"three")
        .unwrap();

    assert_eq!(read_private(&archive, 64).unwrap(), b"onetwo");
    assert_eq!(read_private(&current, 64).unwrap(), b"three");
}
