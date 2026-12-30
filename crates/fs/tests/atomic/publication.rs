#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    fs::{self, File},
    io::{ErrorKind, Read},
    sync::Barrier,
    thread,
    time::{Duration, Instant},
};

use kelson_fs::{WriteError, create_private, is_reserved_name, write_private};
use tempfile::tempdir;

#[test]
fn replacement_preserves_the_previous_open_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    write_private(&path, b"previous state").unwrap();
    let mut old = File::open(&path).unwrap();

    write_private(&path, b"new").unwrap();
    let mut previous = Vec::new();
    old.read_to_end(&mut previous).unwrap();
    assert_eq!(previous, b"previous state");
    assert_eq!(fs::read(&path).unwrap(), b"new");
    #[cfg(unix)]
    {
        let new = path.metadata().unwrap();
        assert_ne!(old.metadata().unwrap().ino(), new.ino());
        assert_eq!(new.mode() & 0o7777, 0o600);
    }

    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn concurrent_creators_publish_exactly_one_complete_file() {
    // The creators have to overlap to race, so try many new files.
    const ROUNDS: usize = 200;
    const TIME_LIMIT: Duration = Duration::from_secs(1);

    let started = Instant::now();
    for _ in (0..ROUNDS).take_while(|_| started.elapsed() < TIME_LIMIT) {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state");
        let start = Barrier::new(2);
        let create = |contents: &'static [u8]| {
            start.wait();

            create_private(&path, contents).map(|()| contents)
        };

        let (first, second) = thread::scope(|scope| {
            let worker = scope.spawn(|| create(b"first"));
            let second = create(b"second");

            (worker.join().unwrap(), second)
        });

        let (contents, error) = match (first, second) {
            (Ok(bytes), Err(WriteError::AlreadyExists(error)))
            | (Err(WriteError::AlreadyExists(error)), Ok(bytes)) => (bytes, error),
            results => panic!("expected one successful create, got {results:?}"),
        };

        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), contents);
        #[cfg(unix)]
        assert_eq!(path.metadata().unwrap().mode() & 0o7777, 0o600);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

// The check of the existing file before a write can overlap the replacement by another writer.
#[test]
fn writes_without_a_lock_do_not_fail_each_other() {
    const WRITERS: usize = 4;
    const ROUNDS: usize = 200;

    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    write_private(&path, b"first").unwrap();
    let write = || -> Vec<_> {
        (0..ROUNDS)
            .filter_map(|_| write_private(&path, b"next").err())
            .collect()
    };

    let failures: Vec<_> = thread::scope(|scope| {
        let writers: Vec<_> = (0..WRITERS).map(|_| scope.spawn(write)).collect();

        writers
            .into_iter()
            .flat_map(|writer| writer.join().unwrap())
            .collect()
    });

    assert!(
        failures.is_empty(),
        "{} writes failed, first: {:?}",
        failures.len(),
        failures.first()
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn the_reserved_name_check_matches_what_a_write_refuses() {
    let dir = tempdir().unwrap();
    for (name, reserved) in [
        ("~a.KFS", true),
        ("~b.kfs", true),
        ("~c.Kfs", true),
        ("~.KFS", true),
        (".tmpabcdef", false),
        ("_tmpabcdef", false),
        ("state.KFS", false),
        ("~state.KFS.bak", false),
        ("~", false),
        ("~KFS", false),
        (".KFS", false),
    ] {
        assert_eq!(is_reserved_name(name), reserved, "{name}");
        let result = create_private(dir.path().join(name), b"state");
        if reserved {
            assert!(
                matches!(
                    &result,
                    Err(WriteError::BeforePublish(error)) if error.kind() == ErrorKind::InvalidInput
                ),
                "{name}: {result:?}"
            );
        } else {
            result.unwrap();
        }
    }

    assert!(!is_reserved_name(""));
}

#[test]
fn missing_parent_is_not_created() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("missing/state");
    let result = write_private(&path, b"unpublished");
    assert!(
        matches!(&result, Err(WriteError::BeforePublish(e)) if e.kind() == ErrorKind::NotFound),
        "{result:?}"
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn a_failed_exclusive_publication_is_not_a_conflict() {
    let dir = tempdir().unwrap();
    // A name one byte over the limit fails only when the staged file is published under it.
    let path = dir.path().join("n".repeat(256));

    let result = create_private(&path, b"state");
    assert!(
        matches!(result, Err(WriteError::BeforePublish(_))),
        "{result:?}"
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn long_local_paths_support_exclusive_creation_and_first_lock() {
    use kelson_fs::{FileLock, LockMode, read_private};

    let root = tempdir().unwrap();
    let segment = "long".repeat(23);
    let parent = root.path().join(&segment).join(&segment).join(&segment);
    fs::create_dir_all(&parent).unwrap();
    let path = parent.join("state");
    let _guard = FileLock::acquire(parent.join("state.lock"), LockMode::Exclusive).unwrap();
    create_private(&path, b"old").unwrap();
    let result = create_private(&path, b"lost");
    assert!(
        matches!(result, Err(WriteError::AlreadyExists(_))),
        "{result:?}"
    );
    assert_eq!(read_private(&path, 3).unwrap(), b"old");
    write_private(&path, b"new").unwrap();
    assert_eq!(read_private(&path, 3).unwrap(), b"new");
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 2);
}
