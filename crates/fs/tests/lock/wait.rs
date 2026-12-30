use std::{
    fs,
    io::{self, ErrorKind},
    os::unix::fs::MetadataExt,
    path::Path,
    process,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

use kelson_fs::{
    FileLock,
    LockMode::{Exclusive, Shared},
    Refusal, create_private_dir, refusal, write_private,
};
use tempfile::tempdir;

// A waiter has this long to report its result after the holder releases the lock.
const RESULT_TIMEOUT: Duration = Duration::from_secs(10);

type Acquire = fn(&Path) -> io::Result<FileLock>;

#[test]
fn blocking_acquisitions_wait_for_the_holder() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    let acquisitions: [(&str, Acquire); 2] = [
        ("shared", |path| FileLock::acquire(path, Shared)),
        ("exclusive", |path| FileLock::acquire(path, Exclusive)),
    ];
    for (case, acquire) in acquisitions {
        let holder = FileLock::acquire(&path, Exclusive).unwrap();
        let waiter = start_waiter(&path, case, acquire).unwrap();

        drop(holder);
        let result = waiter.recv_timeout(RESULT_TIMEOUT);
        assert!(matches!(result, Ok(Ok(_))), "{case}: {result:?}");
    }
}

#[test]
fn a_waiter_rejects_a_lock_file_replaced_while_it_waited() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    write_private(&path, b"").unwrap();
    let acquisitions: [(&str, Acquire); 2] = [
        ("acquire", |path| FileLock::acquire(path, Exclusive)),
        ("acquire_existing", |path| {
            FileLock::acquire_existing(path, Exclusive)
        }),
    ];
    for (case, acquire) in acquisitions {
        let holder = FileLock::acquire(&path, Exclusive).unwrap();
        let waiter = start_waiter(&path, case, acquire).unwrap();
        fs::remove_file(&path).unwrap();
        write_private(&path, b"").unwrap();

        drop(holder);
        let result = waiter.recv_timeout(RESULT_TIMEOUT);
        assert!(
            matches!(&result, Ok(Err(error)) if error.kind() == ErrorKind::Other),
            "{case}: {result:?}"
        );
    }
}

#[test]
fn a_waiter_whose_lock_file_is_removed_learns_what_happened() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    // `acquire` creates a missing file, so its `NotFound` would point at the directory.
    // `acquire_existing` creates none, and the file that it was to lock is gone.
    let acquisitions: [(&str, Acquire, ErrorKind, Option<Refusal>); 2] = [
        (
            "acquire",
            |path| FileLock::acquire(path, Exclusive),
            ErrorKind::Other,
            Some(Refusal::Changed),
        ),
        (
            "acquire_existing",
            |path| FileLock::acquire_existing(path, Exclusive),
            ErrorKind::NotFound,
            None,
        ),
    ];
    for (case, acquire, kind, reason) in acquisitions {
        let holder = FileLock::acquire(&path, Exclusive).unwrap();
        let waiter = start_waiter(&path, case, acquire).unwrap();
        fs::remove_file(&path).unwrap();

        drop(holder);
        let error = waiter.recv_timeout(RESULT_TIMEOUT).unwrap().unwrap_err();
        assert_eq!(
            (error.kind(), refusal(&error)),
            (kind, reason),
            "{case}: {error}"
        );
    }
}

#[test]
fn a_waiter_whose_directory_is_removed_reports_it_as_missing() {
    let root = tempdir().unwrap();
    let dir = root.path().join("state");
    create_private_dir(&dir).unwrap();
    let path = dir.join("state.lock");
    let holder = FileLock::acquire(&path, Exclusive).unwrap();
    let waiter = start_waiter(&path, "acquire", |path| FileLock::acquire(path, Exclusive)).unwrap();
    fs::remove_dir_all(&dir).unwrap();

    drop(holder);
    let error = waiter.recv_timeout(RESULT_TIMEOUT).unwrap().unwrap_err();
    assert_eq!(
        (error.kind(), refusal(&error)),
        (ErrorKind::NotFound, None),
        "{error}"
    );
}

// Runs `acquire` on another thread and returns once that thread waits for the lock on `path`.
// The caller must hold a conflicting lock.
fn start_waiter(
    path: &Path,
    case: &str,
    acquire: Acquire,
) -> io::Result<Receiver<io::Result<FileLock>>> {
    const BLOCK_TIMEOUT: Duration = Duration::from_secs(10);

    let pid = process::id().to_string();
    let inode = format!(":{}", path.metadata()?.ino());
    let (send, receive) = mpsc::channel();
    let waited = path.to_owned();
    thread::spawn(move || {
        let _ = send.send(acquire(&waited));
    });

    let started = Instant::now();
    loop {
        // A waiter reads "1: -> FLOCK ADVISORY WRITE <pid> <major>:<minor>:<inode> 0 EOF".
        let waiting = fs::read_to_string("/proc/locks")?.lines().any(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();

            matches!(fields[..], [_, "->", _, _, _, owner, file, ..]
                if owner == pid && file.ends_with(&inode))
        });

        if waiting {
            return Ok(receive);
        }

        let early = receive.try_recv();
        assert!(
            early.is_err(),
            "{case}: finished while the lock was held: {early:?}"
        );
        assert!(
            started.elapsed() < BLOCK_TIMEOUT,
            "{case}: no waiter for {path:?} in /proc/locks"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
