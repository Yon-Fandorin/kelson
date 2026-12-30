//! Checks contention and lock failures in a held directory.

use std::fs::TryLockError;
#[cfg(unix)]
use std::{
    io::{self, ErrorKind},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Instant,
};

use kelson_fs::{FileLock, LockMode, PrivateDir};

#[cfg(unix)]
use super::support::RACE_TIME;
use super::support::state;

#[test]
fn try_lock_reports_contention_as_an_error() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let guard = dir.lock("lock", LockMode::Exclusive).unwrap();

    for mode in [LockMode::Shared, LockMode::Exclusive] {
        let result = dir.try_lock("lock", mode);
        assert!(
            matches!(result, Err(TryLockError::WouldBlock)),
            "{result:?}"
        );
    }

    // The path functions and the held directory lock the same file.
    let result = FileLock::try_acquire(path.join("lock"), LockMode::Exclusive);
    assert!(
        matches!(result, Err(TryLockError::WouldBlock)),
        "{result:?}"
    );

    drop(guard);
    let _guard = dir.try_lock("lock", LockMode::Exclusive).unwrap();
}

#[cfg(unix)]
#[test]
fn a_lock_file_removed_during_acquisition_is_not_reported_as_missing() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let stop = AtomicBool::new(false);

    let missing = thread::scope(|scope| {
        scope.spawn(|| {
            // Removing a lock file is misuse. It only provokes the race here.
            while !stop.load(Ordering::Relaxed) {
                let _ = dir.remove_file("lock");
            }
        });

        let mut missing = None;
        let started = Instant::now();
        while missing.is_none() && started.elapsed() < RACE_TIME {
            let results = [
                dir.lock("lock", LockMode::Exclusive).map(drop),
                dir.try_lock("lock", LockMode::Exclusive)
                    .map(drop)
                    .map_err(io::Error::from),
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
