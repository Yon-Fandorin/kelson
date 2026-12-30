use std::{fs, io::ErrorKind, os::unix::fs::symlink, sync::Barrier, thread};

use kelson_fs::{PrivateDir, create_private_dir, create_private_dir_all};

use super::support::{
    ClearAcls, acl, assert_denials_only, assert_system_denial, chmod, names, private_dir,
};

#[test]
fn every_directory_created_with_its_parents_gets_no_entry_that_allows_access() {
    const CALLERS: usize = 8;

    let (root, dir) = private_dir().unwrap();
    let _acls = ClearAcls(root.path().to_owned());
    for entry in [
        "everyone allow list,search,add_file,file_inherit,directory_inherit",
        "everyone deny writesecurity,file_inherit,directory_inherit",
    ] {
        chmod(&dir, &["+a", entry]);
    }

    let link = root.path().join("link");
    symlink(&dir, &link).unwrap();

    let start = Barrier::new(CALLERS);
    thread::scope(|scope| {
        for _ in 0..CALLERS {
            scope.spawn(|| {
                start.wait();
                create_private_dir_all(dir.join("a/b/c")).unwrap();
            });
        }
    });

    // Below a link, the ACL is changed by the path that the link leads to.
    create_private_dir_all(link.join("d")).unwrap();

    for made in ["a", "a/b", "a/b/c", "d"] {
        assert_denials_only(&dir.join(made));
    }

    assert_eq!(names(&dir).unwrap(), ["a", "d"]);
}

#[test]
fn a_new_private_directory_is_never_seen_with_an_entry_that_allows_access() {
    const DIRECTORIES: usize = 300;

    let (root, dir) = private_dir().unwrap();
    let _acls = ClearAcls(root.path().to_owned());
    chmod(&dir, &["+a", "everyone allow read,directory_inherit"]);
    let paths: Vec<_> = (0..DIRECTORIES).map(|n| dir.join(n.to_string())).collect();

    thread::scope(|scope| {
        let creator = scope.spawn(|| {
            for path in &paths {
                create_private_dir(path).unwrap();
            }
        });

        // Looks at each directory as soon as its name exists.
        for path in &paths {
            let entries = loop {
                // Asked before the look, so that a name that came with the last creation counts.
                let done = creator.is_finished();
                match acl(path) {
                    Ok(entries) => break entries,
                    Err(error) if error.kind() == ErrorKind::NotFound && !done => {
                        thread::yield_now();
                    },
                    Err(error) => panic!("{path:?}: {error}"),
                }
            };

            assert!(
                entries.iter().all(|entry| !entry.allow),
                "{path:?}: {entries:?}"
            );
        }
    });

    assert_eq!(names(&dir).unwrap().len(), DIRECTORIES);
}

#[test]
fn a_parent_that_keeps_a_new_directory_from_being_renamed_still_takes_one() {
    for entry in [
        "everyone deny delete_child",
        "everyone deny delete,directory_inherit",
    ] {
        let (root, dir) = private_dir().unwrap();
        let _acls = ClearAcls(root.path().to_owned());
        chmod(&dir, &["+a", "everyone allow read,directory_inherit"]);
        chmod(&dir, &["+a", entry]);

        create_private_dir(dir.join("made")).unwrap();
        let held = PrivateDir::open(&dir).unwrap();
        held.create_private_dir("held-made").unwrap();

        assert_eq!(names(&dir).unwrap(), ["held-made", "made"], "{entry}");
        for name in ["made", "held-made"] {
            let entries = acl(&dir.join(name)).unwrap();
            assert!(
                entries.iter().all(|entry| !entry.allow),
                "{entry}: {entries:?}"
            );
        }
    }
}

#[test]
fn creations_of_one_directory_at_the_same_time_leave_one_and_nothing_else() {
    const ROUNDS: usize = 50;
    const CALLERS: usize = 4;

    let (root, dir) = private_dir().unwrap();
    let _acls = ClearAcls(root.path().to_owned());
    chmod(&dir, &["+a", "everyone allow read,directory_inherit"]);

    for round in 0..ROUNDS {
        let path = dir.join(round.to_string());
        let start = Barrier::new(CALLERS);
        let results: Vec<_> = thread::scope(|scope| {
            let callers: Vec<_> = (0..CALLERS)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();

                        create_private_dir(&path)
                    })
                })
                .collect();

            callers
                .into_iter()
                .map(|caller| caller.join().unwrap())
                .collect()
        });

        assert_eq!(
            results.iter().filter(|result| result.is_ok()).count(),
            1,
            "{results:?}"
        );
        assert!(
            results
                .iter()
                .filter_map(|result| result.as_ref().err())
                .all(|error| error.kind() == ErrorKind::AlreadyExists),
            "{results:?}"
        );
    }

    assert_eq!(names(&dir).unwrap().len(), ROUNDS);
}

#[test]
fn a_new_directory_that_cannot_be_made_private_does_not_stay_behind() {
    // Without `list` the new directory cannot be opened, and without `readsecurity` its ACL cannot
    // be read.
    for denied in ["list", "readsecurity"] {
        let (root, dir) = private_dir().unwrap();
        let _acls = ClearAcls(root.path().to_owned());
        chmod(&dir, &["+a", "user:daemon allow list,directory_inherit"]);
        let entry = format!("everyone deny {denied},directory_inherit,only_inherit");
        chmod(&dir, &["+a", &entry]);

        assert_system_denial(create_private_dir(dir.join("entries")));
        assert!(names(&dir).unwrap().is_empty(), "{denied}");
    }
}

#[test]
fn new_entries_of_a_moved_directory_get_no_entry_that_allows_access() {
    let (root, dir) = private_dir().unwrap();
    let _acls = ClearAcls(root.path().to_owned());
    let held = PrivateDir::open(&dir).unwrap();
    let moved = root.path().join("moved");
    fs::rename(&dir, &moved).unwrap();
    chmod(
        &moved,
        &["+a", "everyone allow read,file_inherit,directory_inherit"],
    );

    held.write_private("file", "data").unwrap();
    held.create_private_dir("directory").unwrap();

    for name in ["file", "directory"] {
        assert!(acl(&moved.join(name)).unwrap().is_empty(), "{name}");
    }
}
