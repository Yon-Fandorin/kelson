use std::{
    env,
    fs::{self, File, TryLockError},
    io::ErrorKind,
    path::Path,
    process::Command,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
#[cfg(unix)]
use std::{
    os::unix::fs::MetadataExt,
    sync::atomic::{AtomicBool, Ordering},
};

use kelson_fs::{
    FileLock, LockMode,
    LockMode::{Exclusive, Shared},
};
use tempfile::tempdir;

#[test]
fn both_readers_must_release_the_lock_before_a_writer_can_enter() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    let first = FileLock::acquire(&path, Shared).unwrap();
    let second = FileLock::try_acquire(&path, Shared).unwrap();
    #[cfg(unix)]
    assert_eq!(path.metadata().unwrap().mode() & 0o7777, 0o600);

    drop(first);
    assert_contended(&path, Exclusive);
    drop(second);

    let _writer = FileLock::try_acquire(&path, Exclusive).unwrap();
    assert_contended(&path, Shared);
    assert_contended(&path, Exclusive);
}

#[test]
fn a_blocking_exclusive_lock_excludes_readers_and_writers() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");

    // `acquire` creates the file that `acquire_existing` then locks.
    let holder = FileLock::acquire(&path, Exclusive).unwrap();
    assert_contended(&path, Shared);
    assert_contended(&path, Exclusive);
    drop(holder);

    let _holder = FileLock::acquire_existing(&path, Exclusive).unwrap();
    assert_contended(&path, Shared);
    assert_contended(&path, Exclusive);
}

// Only a removal between the open and the last check of a lock file shows this, so try for a while.
#[cfg(unix)]
#[test]
fn a_lock_file_removed_during_acquisition_is_not_reported_as_missing() {
    const RACE_TIME: Duration = Duration::from_secs(1);

    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    let stop = AtomicBool::new(false);

    let missing = thread::scope(|scope| {
        scope.spawn(|| {
            // Removing a lock file is misuse. It only provokes the race here.
            while !stop.load(Ordering::Relaxed) {
                let _ = fs::remove_file(&path);
            }
        });

        let mut missing = None;
        let started = Instant::now();
        while missing.is_none() && started.elapsed() < RACE_TIME {
            let results = [
                FileLock::acquire(&path, Exclusive).map(drop),
                FileLock::try_acquire(&path, Exclusive)
                    .map(drop)
                    .map_err(Into::into),
            ];
            missing = results
                .into_iter()
                .filter_map(Result::err)
                .find(|error| error.kind() == ErrorKind::NotFound);
        }

        stop.store(true, Ordering::Relaxed);

        missing
    });

    assert!(missing.is_none(), "{missing:?}");
}

#[test]
fn a_failure_to_create_or_open_a_lock_file_is_not_reported_as_contention() {
    let dir = tempdir().unwrap();
    let missing = dir.path().join("missing").join("state.lock");
    let occupied = dir.path().join("occupied.lock");
    fs::create_dir(&occupied).unwrap();

    let result = FileLock::try_acquire(&missing, Exclusive);
    assert!(
        matches!(&result, Err(TryLockError::Error(e)) if e.kind() == ErrorKind::NotFound),
        "{result:?}"
    );
    let result = FileLock::acquire(&missing, Exclusive);
    assert!(
        matches!(&result, Err(e) if e.kind() == ErrorKind::NotFound),
        "{result:?}"
    );
    // The kind of this error depends on the platform and the mode.
    for mode in [Shared, Exclusive] {
        let result = FileLock::try_acquire(&occupied, mode);
        assert!(
            matches!(result, Err(TryLockError::Error(_))),
            "{mode:?}: {result:?}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_lock_failure_is_not_reported_as_contention() {
    use rustix::{
        fs::{Mode, OFlags, open},
        io::Errno,
    };

    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    File::create_new(&path).unwrap();
    // The kernel refuses to lock a handle that was opened only to name the file.
    let unlockable =
        || File::from(open(&path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty()).unwrap());

    let refused = Some(Errno::BADF.raw_os_error());

    let result = FileLock::try_from_file(unlockable(), Exclusive);
    assert!(
        matches!(&result, Err(TryLockError::Error(e)) if e.raw_os_error() == refused),
        "{result:?}"
    );
    let result = FileLock::from_file(unlockable(), Exclusive);
    assert!(
        matches!(&result, Err(e) if e.raw_os_error() == refused),
        "{result:?}"
    );
}

#[test]
fn lock_contention_crosses_process_boundaries() {
    const PROBE: &str = "KELSON_FS_LOCK_PROBE";
    const MARKER: &str = ".kelson-fs-lock-probe";
    const CHILD_TIMEOUT: Duration = Duration::from_secs(15);

    // An inherited environment variable alone must not turn the parent into a child.
    if env::var_os(PROBE).is_some() && Path::new(MARKER).try_exists().unwrap() {
        let outcome = match FileLock::try_acquire("state.lock", Exclusive) {
            Ok(_) => "acquired",
            Err(TryLockError::WouldBlock) => "busy",
            Err(TryLockError::Error(error)) => panic!("the lock probe failed: {error}"),
        };

        File::create_new(outcome).unwrap();

        return;
    }

    let dir = tempdir().unwrap();
    File::create_new(dir.path().join(MARKER)).unwrap();
    let path = dir.path().join("state.lock");
    let guard = FileLock::acquire(&path, Shared).unwrap();
    let probe = |expected: &str| {
        let mut child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "contention::lock_contention_crosses_process_boundaries",
            ])
            .current_dir(dir.path())
            .env(PROBE, "1")
            .spawn()
            .unwrap();
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }

            if start.elapsed() > CHILD_TIMEOUT {
                let _ = child.kill();
                child.wait().unwrap();
                panic!("child did not finish the {expected} lock probe");
            }

            thread::sleep(Duration::from_millis(10));
        }

        assert!(
            dir.path().join(expected).is_file(),
            "missing child result: {expected}"
        );
    };

    probe("busy");
    drop(guard);
    probe("acquired");
    let _again = FileLock::try_acquire(&path, Exclusive).unwrap();
}

#[test]
fn simultaneous_first_readers_share_one_persistent_file() {
    use std::sync::Barrier;

    // Only overlapping creations reach the conflict path, so try many new files. Windows runs one
    // round: under load a publisher can keep its handle open past the lock retries, which
    // `acquire` reports as documented, and the conflict handling is the same on every platform.
    const ROUNDS: usize = if cfg!(windows) { 1 } else { 200 };
    const TIME_LIMIT: Duration = Duration::from_secs(1);

    let started = Instant::now();
    for _ in (0..ROUNDS).take_while(|_| started.elapsed() < TIME_LIMIT) {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.lock");
        let start = Barrier::new(2);
        let acquire = || {
            start.wait();

            FileLock::try_acquire(&path, Shared).unwrap()
        };

        let (_first, _second) = thread::scope(|scope| {
            let other = scope.spawn(acquire);

            (acquire(), other.join().unwrap())
        });

        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        #[cfg(unix)]
        {
            let current = path.metadata().unwrap();
            for guard in [&_first, &_second] {
                let locked = guard.file().metadata().unwrap();
                assert_eq!((locked.dev(), locked.ino()), (current.dev(), current.ino()));
            }
        }

        assert_contended(&path, Exclusive);
    }
}

#[track_caller]
fn assert_contended(path: &Path, mode: LockMode) {
    const TRY_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(10);

    // Keep the holder on the calling thread so a blocking regression can time out.
    let attempted = path.to_owned();
    let (send, receive) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = send.send(FileLock::try_acquire(attempted, mode));
    });

    let result = receive.recv_timeout(TRY_ACQUIRE_TIMEOUT);
    assert!(
        matches!(result, Ok(Err(TryLockError::WouldBlock))),
        "expected immediate contention for {mode:?} on {path:?}, got {result:?}"
    );
    assert!(worker.join().is_ok());
}
