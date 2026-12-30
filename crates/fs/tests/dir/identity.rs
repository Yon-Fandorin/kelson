#![cfg(unix)]

use std::{
    fs,
    io::{self, ErrorKind, Write},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Instant,
};

use kelson_fs::{FileLock, LockMode, PrivateDir, Refusal, WriteError, create_private_dir, refusal};

use super::support::{RACE_TIME, entry_results, listed, names, open_results, state};

#[test]
fn work_stays_in_the_opened_directory_after_its_path_changes() {
    let (root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let moved = root.path().join("moved");
    fs::rename(&path, &moved).unwrap();
    create_private_dir(&path).unwrap();

    let _guard = dir.lock("lock", LockMode::Exclusive).unwrap();
    dir.write_private("a", "1").unwrap();
    dir.create_private("b", "1").unwrap();
    assert_eq!(dir.read_private("a", 1).unwrap(), b"1");
    dir.remove_file("a").unwrap();
    dir.sync_all().unwrap();

    assert_eq!(names(&moved).unwrap(), ["b", "lock"]);
    assert!(names(&path).unwrap().is_empty());

    assert_eq!(listed(&dir).unwrap(), ["b", "lock"]);
    dir.rename_new("b", "c").unwrap();
    dir.create_private_dir("sub").unwrap();
    let sub = dir.open_dir("sub").unwrap();
    assert_eq!(dir.read_private_snapshot("c", 1).unwrap().1, b"1");
    dir.open_private_append("c")
        .unwrap()
        .write_all(b"2")
        .unwrap();
    assert_eq!(fs::read(moved.join("c")).unwrap(), b"12");
    assert_eq!(names(&moved).unwrap(), ["c", "lock", "sub"]);
    assert!(names(&path).unwrap().is_empty());

    // The opened subdirectory moves on its own too.
    let elsewhere = root.path().join("elsewhere");
    fs::rename(moved.join("sub"), &elsewhere).unwrap();
    sub.write_private("a", "2").unwrap();
    assert_eq!(listed(&sub).unwrap(), ["a"]);
    assert_eq!(names(&elsewhere).unwrap(), ["a"]);
}

#[test]
fn moving_the_directory_never_makes_a_file_look_missing() {
    let (root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    dir.write_private("a", "1").unwrap();
    drop(dir.lock("lock", LockMode::Exclusive).unwrap());
    let moved = root.path().join("moved");
    let stop = AtomicBool::new(false);

    let (successes, missing) = thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                fs::rename(&path, &moved).unwrap();
                fs::rename(&moved, &path).unwrap();
            }
        });

        let mut successes = [0; 3];
        let mut missing = Vec::new();
        let started = Instant::now();
        while started.elapsed() < RACE_TIME {
            let results = [
                dir.read_private("a", 1).map(drop),
                dir.write_private("a", "1").map_err(WriteError::into_cause),
                dir.try_lock("lock", LockMode::Exclusive)
                    .map(drop)
                    .map_err(io::Error::from),
            ];
            for (count, result) in successes.iter_mut().zip(results) {
                match result {
                    Ok(()) => *count += 1,
                    Err(error) if error.kind() == ErrorKind::NotFound => missing.push(error),
                    Err(_) => {},
                }
            }
        }

        // Nothing above panics, so the renaming thread always learns that it can stop.
        stop.store(true, Ordering::Relaxed);

        (successes, missing)
    });

    assert!(missing.is_empty(), "{:?}", missing.first());
    assert!(successes.iter().all(|&count| count > 0), "{successes:?}");
}

#[test]
fn a_deleted_directory_is_not_reported_as_a_missing_file() {
    use std::os::fd::OwnedFd;

    let (root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let handle = fs::File::open(&path).unwrap();
    let guard = FileLock::acquire(root.path().join("lock"), LockMode::Exclusive).unwrap();
    fs::remove_dir(&path).unwrap();

    // A new directory at the old path does not bring the held one back.
    for recreated in [false, true] {
        if recreated {
            create_private_dir(&path).unwrap();
        }

        for result in open_results(&dir, "a")
            .into_iter()
            .chain([
                dir.remove_file("a"),
                dir.remove_file_if_exists("a").map(drop),
                dir.remove_leftovers(&guard),
            ])
            .chain(entry_results(&dir))
        {
            assert_deleted(&result.unwrap_err());
        }
    }

    assert_deleted(&PrivateDir::try_from(OwnedFd::from(handle)).unwrap_err());
    assert!(names(&path).unwrap().is_empty());
}

#[test]
fn a_directory_deleted_after_a_listing_started_is_not_listed_as_empty() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let mut entries = dir.names().unwrap();
    fs::remove_dir(&path).unwrap();

    assert_deleted(&entries.next().unwrap().unwrap_err());
    assert!(entries.next().is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn a_listing_reports_deletion_even_after_search_permission_is_lost() {
    use std::os::unix::fs::PermissionsExt;

    for mode in [0o400, 0o000] {
        let (_root, path) = state().unwrap();
        let dir = PrivateDir::open(&path).unwrap();
        let mut before = dir.names().unwrap();
        let mut after = dir.names().unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        assert!(before.next().is_none());

        fs::remove_dir(&path).unwrap();
        assert_deleted(&after.next().unwrap().unwrap_err());
        assert!(after.next().is_none());
    }
}

// Some file systems leave out "." and "..", so even the first read can return no entries.
#[cfg(target_os = "linux")]
#[test]
fn an_empty_directory_is_still_there_after_a_missing_file_lookup() {
    use rustix::fs::tell;

    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();

    assert_eq!(dir.read_private_if_exists("missing", 1).unwrap(), None);
    // Duplicates of the descriptor share this position. Only some file systems, such as ext4, move
    // it when a read returns no entry.
    assert_eq!(tell(&dir).unwrap(), 0);
    assert!(dir.names().unwrap().next().is_none());
}

#[test]
fn a_directory_that_stops_being_private_is_refused() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let (root, path) = state().unwrap();
    symlink(&path, root.path().join("link")).unwrap();
    for link in ["link", "link/", "link/."] {
        assert!(PrivateDir::open(root.path().join(link)).is_err(), "{link}");
    }

    let dir = PrivateDir::open(&path).unwrap();
    dir.write_private("a", "1").unwrap();
    fs::write(path.join("~A1B2C3D.KFS"), "part").unwrap();
    let guard = FileLock::acquire(root.path().join("lock"), LockMode::Exclusive).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o770)).unwrap();
    for result in open_results(&dir, "a")
        .into_iter()
        .chain([
            dir.remove_file("a"),
            dir.remove_file_if_exists("a").map(drop),
            dir.remove_leftovers(&guard),
            PrivateDir::open(&path).map(drop),
        ])
        .chain(entry_results(&dir))
    {
        let error = result.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::PermissionDenied, "{error}");
    }

    // Flushing is the one method that does not check the directory.
    dir.sync_all().unwrap();

    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(dir.read_private("a", 1).unwrap(), b"1");
    assert_eq!(names(&path).unwrap(), ["a", "~A1B2C3D.KFS"]);
}

#[test]
fn a_directory_opened_by_the_caller_is_checked_and_can_be_listed() {
    use std::os::{fd::OwnedFd, unix::fs::PermissionsExt};

    use rustix::fs::{Dir, Mode, OFlags, mkdirat, openat};

    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    mkdirat(&dir, "sub", Mode::RWXU).unwrap();
    #[cfg(target_os = "linux")]
    let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let open = |name| openat(&dir, name, flags, Mode::empty()).unwrap();

    let sub = PrivateDir::try_from(open("sub")).unwrap();
    sub.write_private("a", "1").unwrap();
    sub.sync_all().unwrap();
    assert_eq!(names(&path.join("sub")).unwrap(), ["a"]);
    // Every listing starts over, whether or not the file system lists "." and "..".
    for _ in 0..2 {
        assert!(
            Dir::read_from(&sub)
                .unwrap()
                .any(|entry| entry.unwrap().file_name() == c"a")
        );
    }

    fs::set_permissions(path.join("sub"), fs::Permissions::from_mode(0o777)).unwrap();
    let error = PrivateDir::try_from(open("sub")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);

    let file = fs::File::open(path.join("sub/a")).unwrap();
    let error = PrivateDir::try_from(OwnedFd::from(file)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotADirectory);
}

#[track_caller]
fn assert_deleted(error: &io::Error) {
    assert_eq!(error.kind(), ErrorKind::Other, "{error}");
    assert_eq!(refusal(error), Some(Refusal::DirectoryDeleted), "{error}");
}
