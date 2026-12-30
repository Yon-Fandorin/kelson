use std::{
    fs,
    io::{self, ErrorKind},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};
#[cfg(unix)]
use std::{
    fs::{File, Permissions},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    time::{Duration, Instant},
};

use kelson_fs::{
    PrivateDir, create_private, private_metadata, private_sidecar_metadata, read_private,
    read_private_if_exists, read_private_snapshot, read_private_snapshot_if_exists, write_private,
};
use tempfile::tempdir;

#[cfg(windows)]
use super::support::icacls;
use super::support::private_dir;

#[test]
fn read_distinguishes_missing_empty_and_oversized_files() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    assert_eq!(
        read_private(&path, 0).unwrap_err().kind(),
        ErrorKind::NotFound
    );

    create_private(&path, b"").unwrap();
    assert!(read_private(&path, 0).unwrap().is_empty());

    write_private(&path, b"123").unwrap();
    assert_eq!(read_private(&path, 3).unwrap(), b"123");
    assert_eq!(read_private(&path, u64::MAX).unwrap(), b"123");
    assert_eq!(
        read_private(&path, 2).unwrap_err().kind(),
        ErrorKind::FileTooLarge
    );
}

#[test]
fn a_read_of_what_is_not_there_is_none() {
    let (root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    for missing in [path.clone(), root.path().join("absent/deeper/state")] {
        assert!(
            read_private_snapshot_if_exists(&missing, 3)
                .unwrap()
                .is_none(),
            "{missing:?}"
        );
        assert_eq!(
            read_private_if_exists(&missing, 3).unwrap(),
            None,
            "{missing:?}"
        );
    }

    write_private(&path, b"").unwrap();
    assert_eq!(read_private_if_exists(&path, 3).unwrap(), Some(Vec::new()));
    let (metadata, bytes) = read_private_snapshot_if_exists(&path, 0).unwrap().unwrap();
    assert_eq!(metadata.len(), 0);
    assert!(bytes.is_empty());
    write_private(&path, b"old").unwrap();
    assert_eq!(
        read_private_if_exists(&path, 3).unwrap().as_deref(),
        Some(&b"old"[..])
    );
}

#[test]
fn a_read_of_what_is_there_and_refused_is_an_error() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    let kind = |path: &Path| {
        let result = read_private_if_exists(path, 3)
            .map(drop)
            .map_err(|e| e.kind());
        let snapshot = read_private_snapshot_if_exists(path, 3)
            .map(drop)
            .map_err(|e| e.kind());
        assert_eq!(snapshot, result, "{path:?}");
        result
    };

    write_private(&path, b"long").unwrap();
    assert_eq!(kind(&path), Err(ErrorKind::FileTooLarge));
    assert_eq!(kind(&dir.join("~x.KFS")), Err(ErrorKind::InvalidInput));
    fs::create_dir(dir.join("sub")).unwrap();
    assert!(kind(&dir.join("sub")).is_err());
    #[cfg(unix)]
    {
        // A parent that is a file, and a link that leads nowhere, are not a missing file.
        assert_eq!(kind(&path.join("state")), Err(ErrorKind::NotADirectory));
        symlink(dir.join("nowhere"), dir.join("dangling")).unwrap();
        assert!(kind(&dir.join("dangling")).is_err());

        fs::set_permissions(&path, Permissions::from_mode(0o640)).unwrap();
        assert_eq!(kind(&path), Err(ErrorKind::PermissionDenied));
    }

    #[cfg(windows)]
    {
        icacls(&path, &["/grant", "*S-1-1-0:R"]);
        assert_eq!(kind(&path), Err(ErrorKind::PermissionDenied));
    }
}

// Only a removal between the open and the end of the read shows this, so try for a while.
#[cfg(unix)]
#[test]
fn a_file_removed_while_it_is_read_is_none() {
    const RACE_TIME: Duration = Duration::from_secs(1);

    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    let stop = AtomicBool::new(false);

    thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                write_private(&path, b"content").unwrap();
                fs::remove_file(&path).unwrap();
            }
        });

        let _stop = SetOnDrop(&stop);
        let started = Instant::now();
        while started.elapsed() < RACE_TIME {
            let read = read_private_if_exists(&path, 7).unwrap();
            assert!(
                read.as_deref().is_none_or(|bytes| bytes == b"content"),
                "{read:?}"
            );
        }
    });
}

// The length is checked against the limit of the caller, which can be more than the memory holds.
#[cfg(unix)]
#[test]
fn a_file_too_large_for_memory_is_an_error() {
    // More than the address space of a process, and a sparse file takes no space on disk.
    const LENGTH: u64 = 1 << 50;

    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    create_private(&path, b"").unwrap();
    let file = File::options().write(true).open(&path).unwrap();
    if let Err(error) = file.set_len(LENGTH) {
        eprintln!("skipping the memory check, the file system has no such large files: {error}");
        return;
    }

    let error = read_private(&path, u64::MAX).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutOfMemory, "{error}");
}

#[test]
fn a_snapshot_returns_the_contents_and_metadata_of_the_named_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    write_private(&path, b"original").unwrap();

    let (metadata, bytes) = read_private_snapshot(&path, 64).unwrap();

    assert_eq!(bytes, b"original");
    assert_eq!(metadata.len(), 8);
    #[cfg(unix)]
    assert_eq!(metadata.ino(), path.metadata().unwrap().ino());

    let (optional, contents) = read_private_snapshot_if_exists(&path, 8).unwrap().unwrap();
    assert_eq!(contents, bytes);
    assert_eq!(optional.len(), metadata.len());
    #[cfg(unix)]
    assert_eq!(optional.ino(), metadata.ino());
}

// On Linux, reading the directory waits for a concurrent rename to finish before the reader
// checks which file the name refers to.
#[test]
fn calls_without_a_lock_see_a_whole_file_while_it_is_replaced() {
    // Enough rounds for a call to overlap a replacement on every platform.
    const ROUNDS: usize = 2000;
    const VERSIONS: [&[u8]; 2] = [b"first", b"the second"];

    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    write_private(&path, VERSIONS[0]).unwrap();
    let held = PrivateDir::open(&dir).unwrap();
    let done = AtomicBool::new(false);
    let is_whole = |bytes: &[u8]| VERSIONS.contains(&bytes);
    let round = || -> io::Result<()> {
        let (metadata, bytes) = read_private_snapshot(&path, 64)?;
        assert_eq!(metadata.len(), bytes.len() as u64);
        assert!(is_whole(&bytes), "{bytes:?}");
        assert!(is_whole(&held.read_private("state", 64)?));
        private_metadata(&path)?;
        private_sidecar_metadata(&path)?;

        Ok(())
    };

    let failures: Vec<_> = thread::scope(|scope| {
        scope.spawn(|| {
            for version in VERSIONS.iter().cycle() {
                if done.load(Ordering::Relaxed) {
                    break;
                }

                write_private(&path, version).unwrap();
            }
        });

        // A failed assertion must still stop the writer, or the scope would never end.
        let _stop = SetOnDrop(&done);

        (0..ROUNDS).filter_map(|_| round().err()).collect()
    });

    assert!(
        failures.is_empty(),
        "{} of {ROUNDS} rounds failed, first: {:?}",
        failures.len(),
        failures.first()
    );
}

struct SetOnDrop<'a>(&'a AtomicBool);

impl Drop for SetOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
