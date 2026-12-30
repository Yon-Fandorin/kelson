use std::{fs, io::ErrorKind, panic, sync::Barrier, thread};
#[cfg(windows)]
use std::{
    io,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

#[cfg(windows)]
use kelson_fs::LockMode;
use kelson_fs::{PrivateDir, WriteError};

#[cfg(windows)]
use super::support::RACE_TIME;
use super::support::{listed, names, state, unpublished};

// How many times two callers race for one rename.
const RENAME_RACES: usize = 50;

#[test]
fn a_rename_takes_only_a_free_name() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    dir.write_private("next", "new").unwrap();
    dir.write_private("current", "old").unwrap();
    dir.create_private_dir("sub").unwrap();

    for (from, to) in [
        ("next", "current"),
        ("next", "sub"),
        ("next", "next"),
        ("sub", "current"),
    ] {
        let result = dir.rename_new(from, to);
        assert!(
            matches!(result, Err(WriteError::AlreadyExists(_))),
            "{from} to {to}: {result:?}"
        );
    }

    assert_eq!(listed(&dir).unwrap(), ["current", "next", "sub"]);
    assert_eq!(dir.read_private("next", 3).unwrap(), b"new");
    assert_eq!(dir.read_private("current", 3).unwrap(), b"old");

    for to in ["free", "absent"] {
        let result = dir.rename_new("absent", to).map_err(unpublished);
        assert_eq!(result.unwrap_err().kind(), ErrorKind::NotFound, "{to}");
    }

    dir.rename_new("next", "previous").unwrap();
    dir.rename_new("sub", "moved").unwrap();
    assert_eq!(listed(&dir).unwrap(), ["current", "moved", "previous"]);
    assert_eq!(dir.read_private("previous", 3).unwrap(), b"new");
    dir.open_dir("moved").unwrap();
}

#[test]
fn a_rename_accepts_only_names_that_are_not_reserved() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    dir.write_private("a", "1").unwrap();
    fs::write(path.join("~LEFT.KFS"), "1").unwrap();

    for name in ["", ".", "..", "a/b", "a/", "~LEFT.KFS", "~x.kfs", "n\0l"] {
        for result in [dir.rename_new(name, "free"), dir.rename_new("a", name)] {
            let error = unpublished(result.unwrap_err());
            assert_eq!(error.kind(), ErrorKind::InvalidInput, "{name:?}: {error}");
        }
    }

    assert_eq!(names(&path).unwrap(), ["a", "~LEFT.KFS"]);
}

#[cfg(unix)]
#[test]
fn a_file_that_fails_the_checks_can_be_renamed_and_stays_refused() {
    use std::os::unix::fs::PermissionsExt;

    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    dir.write_private("a", "1").unwrap();
    fs::set_permissions(path.join("a"), fs::Permissions::from_mode(0o644)).unwrap();

    dir.rename_new("a", "aside").unwrap();
    let error = dir.read_private("aside", 1).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::PermissionDenied, "{error}");
}

#[test]
fn of_two_renames_to_one_name_only_one_happens() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();

    for _ in 0..RENAME_RACES {
        dir.write_private("first", "first").unwrap();
        dir.write_private("second", "second").unwrap();
        let [first, second] = race([&["first", "to"], &["second", "to"]], &dir);

        let (winner, loser, lost) = match (first, second) {
            (Ok(()), Err(lost)) => ("first", "second", lost),
            (Err(lost), Ok(())) => ("second", "first", lost),
            outcomes => panic!("{outcomes:?}"),
        };

        assert!(matches!(lost, WriteError::AlreadyExists(_)), "{lost:?}");
        assert_eq!(dir.read_private("to", 6).unwrap(), winner.as_bytes());
        assert_eq!(dir.read_private(loser, 6).unwrap(), loser.as_bytes());
        dir.remove_file("to").unwrap();
        dir.remove_file(loser).unwrap();
    }
}

// Windows opens the file before it moves it, so both calls can move it, one after the other.
#[test]
fn a_file_renamed_to_two_names_at_once_ends_up_under_one() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();

    for _ in 0..RENAME_RACES {
        dir.write_private("from", "1").unwrap();
        let outcomes = race([&["from", "left"], &["from", "right"]], &dir);

        let moved = outcomes.iter().filter(|outcome| outcome.is_ok()).count();
        assert!(moved == 1 || cfg!(windows) && moved == 2, "{outcomes:?}");
        let names = listed(&dir).unwrap();
        let [name] = names.as_slice() else {
            panic!("{names:?} after {outcomes:?}");
        };

        let winner = match name.to_str() {
            Some("left") => 0,
            Some("right") => 1,
            _ => panic!("{name:?} after {outcomes:?}"),
        };

        assert!(outcomes[winner].is_ok(), "{name:?} after {outcomes:?}");
        for lost in outcomes.into_iter().filter_map(Result::err) {
            assert_eq!(unpublished(lost).kind(), ErrorKind::NotFound);
        }

        dir.remove_file(name).unwrap();
    }
}

// Windows clears the attributes of a file before it moves it and puts them back afterwards, also
// when the move is refused.
#[cfg(windows)]
#[test]
fn a_rename_does_not_fail_a_read_that_overlaps_it() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    dir.write_private("record", "1").unwrap();
    dir.write_private("taken", "1").unwrap();

    // The file moves away and back, so its name is read right after a move.
    let failure = first_failed_read(&dir, "record", || {
        dir.rename_new("record", "aside").unwrap();
        dir.rename_new("aside", "record").unwrap();
    });

    assert!(failure.is_none(), "moved: {failure:?}");

    let failure = first_failed_read(&dir, "record", || {
        let refused = dir.rename_new("record", "taken");
        assert!(
            matches!(refused, Err(WriteError::AlreadyExists(_))),
            "{refused:?}"
        );
    });

    assert!(failure.is_none(), "refused: {failure:?}");
}

#[test]
fn a_change_of_case_alone_renames_the_entry() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    dir.write_private("record", "1").unwrap();

    dir.rename_new("record", "Record").unwrap();

    assert_eq!(listed(&dir).unwrap(), ["Record"]);
}

#[cfg(windows)]
#[test]
fn a_held_lock_file_cannot_be_renamed() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let guard = dir.lock("lock", LockMode::Exclusive).unwrap();

    let held = dir.rename_new("lock", "other").map_err(unpublished);
    assert!(held.is_err(), "{held:?}");
    drop(guard);
    dir.rename_new("lock", "other").unwrap();
}

#[cfg(windows)]
#[test]
fn a_rename_keeps_the_attributes_of_what_it_moves() {
    use std::os::windows::fs::MetadataExt;

    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    dir.write_private("a", "1").unwrap();
    dir.write_private("taken", "1").unwrap();
    dir.create_private_dir("sub").unwrap();
    for name in ["a", "sub"] {
        let status = Command::new("attrib")
            .args(["+H", "+R"])
            .arg(path.join(name))
            .status();
        assert!(status.is_ok_and(|status| status.success()), "attrib failed");
    }

    let attributes = |name: &str| fs::metadata(path.join(name)).unwrap().file_attributes();
    let before = [attributes("a"), attributes("sub")];

    for name in ["a", "sub"] {
        let taken = dir.rename_new(name, "taken");
        assert!(
            matches!(taken, Err(WriteError::AlreadyExists(_))),
            "{name}: {taken:?}"
        );
    }

    assert_eq!([attributes("a"), attributes("sub")], before);

    dir.rename_new("a", "b").unwrap();
    dir.rename_new("sub", "other").unwrap();
    assert_eq!([attributes("b"), attributes("other")], before);
}

// Runs two renames at the same time, each given as `[from, to]`.
fn race(renames: [&[&str; 2]; 2], dir: &PrivateDir) -> [Result<(), WriteError>; 2] {
    let start = Barrier::new(renames.len());

    thread::scope(|scope| {
        renames
            .map(|&[from, to]| {
                let start = &start;
                scope.spawn(move || {
                    start.wait();

                    dir.rename_new(from, to)
                })
            })
            .map(|thread| {
                thread
                    .join()
                    .unwrap_or_else(|cause| panic::resume_unwind(cause))
            })
    })
}

// Reads `name` while `rename` runs over and over, and returns the first error other than
// `NotFound`, which a read gets while the file has another name.
#[cfg(windows)]
fn first_failed_read(dir: &PrivateDir, name: &str, rename: impl Fn() + Sync) -> Option<io::Error> {
    let stop = AtomicBool::new(false);

    thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                rename();
            }
        });

        let mut failure = None;
        let started = Instant::now();
        while failure.is_none() && started.elapsed() < RACE_TIME {
            failure = dir
                .read_private(name, 1)
                .err()
                .filter(|error| error.kind() != ErrorKind::NotFound);
        }

        // Nothing above panics, so the renaming thread always learns that it can stop.
        stop.store(true, Ordering::Relaxed);

        failure
    })
}
