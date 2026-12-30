#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    fs::{self, File, TryLockError},
    io::{ErrorKind, Read, Seek, Write},
};

use kelson_fs::{
    FileLock,
    LockMode::{Exclusive, Shared},
    write_private,
};
use tempfile::tempdir;

// A caller who keeps a file open and locks a clone relies on this, as in the example for
// `try_from_file`.
#[test]
fn a_lock_through_a_clone_belongs_to_the_open_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    let open = || {
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .unwrap()
    };

    let (mut kept, other) = (open(), open());
    let clone = |file: &File| file.try_clone().unwrap();

    // A failed attempt drops the clone and leaves the kept file as it was.
    other.lock().unwrap();
    for mode in [Shared, Exclusive] {
        let result = FileLock::try_from_file(clone(&kept), mode);
        assert!(
            matches!(result, Err(TryLockError::WouldBlock)),
            "{mode:?}: {result:?}"
        );
    }

    other.unlock().unwrap();

    for _ in 0..2 {
        let guard = FileLock::try_from_file(clone(&kept), Exclusive).unwrap();
        assert!(matches!(other.try_lock(), Err(TryLockError::WouldBlock)));
        // The kept handle reads and writes what its clone locked.
        kept.rewind().unwrap();
        kept.write_all(b"data").unwrap();
        kept.rewind().unwrap();
        let mut data = [0; 4];
        kept.read_exact(&mut data).unwrap();
        assert_eq!(&data, b"data");

        // Dropping the guard releases the lock although the kept file stays open.
        drop(guard);
        other.try_lock().unwrap();
        other.unlock().unwrap();
    }

    // The documentation warns about a second lock through a clone of a locked file.
    let _guard = FileLock::try_from_file(clone(&kept), Exclusive).unwrap();
    let second = FileLock::try_from_file(clone(&kept), Exclusive);
    if cfg!(windows) {
        assert!(
            matches!(second, Err(TryLockError::WouldBlock)),
            "{second:?}"
        );
    } else {
        // It succeeds, and dropping it releases the lock that the first guard stands for.
        drop(second.unwrap());
        other.try_lock().unwrap();
    }
}

#[test]
fn guard_unlocks_even_with_an_open_duplicate() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    write_private(&path, b"existing").unwrap();
    let guard = FileLock::acquire(&path, Exclusive).unwrap();
    let duplicate = guard.file().try_clone().unwrap();

    drop(guard);
    let next = FileLock::try_acquire(&path, Exclusive).unwrap();
    #[cfg(unix)]
    assert_eq!(
        path.metadata().unwrap().ino(),
        duplicate.metadata().unwrap().ino()
    );
    drop(next);
    drop(duplicate);
    assert_eq!(fs::read(&path).unwrap(), b"existing");
}

#[cfg(unix)]
#[test]
fn a_spawned_program_does_not_inherit_a_lock_handle() {
    use rustix::io::{FdFlags, fcntl_getfd};

    let dir = tempdir().unwrap();
    let guard = FileLock::acquire(dir.path().join("state.lock"), Exclusive).unwrap();

    // An inherited handle would keep the lock if this process died while the program ran.
    assert!(
        fcntl_getfd(guard.file())
            .unwrap()
            .contains(FdFlags::CLOEXEC)
    );
}

#[test]
fn existing_lock_never_creates_a_file_and_accepts_a_reader() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    assert_eq!(
        FileLock::acquire_existing(&path, Shared)
            .unwrap_err()
            .kind(),
        ErrorKind::NotFound
    );
    assert!(!path.exists());

    fs::write(&path, b"existing").unwrap();
    let writer = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    #[cfg(unix)]
    {
        use std::{fs::Permissions, os::unix::fs::PermissionsExt};

        fs::set_permissions(&path, Permissions::from_mode(0o400)).unwrap();
    }

    let shared = FileLock::acquire_existing(&path, Shared).unwrap();
    assert!(matches!(writer.try_lock(), Err(TryLockError::WouldBlock)));
    let reader = FileLock::try_from_file(File::open(&path).unwrap(), Shared).unwrap();
    drop(shared);
    assert!(matches!(writer.try_lock(), Err(TryLockError::WouldBlock)));
    drop(reader);
    writer.try_lock().unwrap();
}

#[test]
fn an_existing_file_that_others_can_read_can_be_locked_in_both_modes() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    fs::write(&path, b"existing").unwrap();
    #[cfg(unix)]
    {
        use std::{fs::Permissions, os::unix::fs::PermissionsExt};

        fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
    }

    drop(FileLock::acquire_existing(&path, Shared).unwrap());
    let writer = FileLock::acquire_existing(&path, Exclusive).unwrap();
    // An exclusive lock opens the file for writing, for example to record its holder.
    let mut handle = writer.file();
    handle.write_all(b"holder").unwrap();
}

#[cfg(windows)]
#[test]
fn a_held_lock_file_cannot_be_removed_or_renamed() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.lock");
    for mode in [Shared, Exclusive] {
        let guard = FileLock::acquire(&path, mode).unwrap();
        assert!(fs::remove_file(&path).is_err(), "{mode:?}");
        assert!(
            fs::rename(&path, dir.path().join("moved")).is_err(),
            "{mode:?}"
        );
        drop(guard);
    }

    fs::remove_file(&path).unwrap();
}
