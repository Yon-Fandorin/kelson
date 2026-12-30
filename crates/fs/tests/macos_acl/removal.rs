use std::{
    fs,
    io::{self, ErrorKind},
};

use kelson_fs::{
    FileLock, LockMode, PrivateDir, Refusal, create_private, is_reserved_name, open_private_append,
    read_private, refusal, replace_existing, write_private,
};

use super::support::{
    ClearAcls, acl, assert_system_denial, chmod, names, private_dir, unpublished,
};

const DENIES_DELETION: &str = "new files in the directory inherit a macOS ACL entry that denies \
                               deleting them; find it with `ls -lde` and remove it from the \
                               directory with `chmod -a# <n>`";

#[test]
fn a_directory_that_passes_on_a_denial_of_deletion_takes_no_new_private_file() {
    let (root, dir) = private_dir().unwrap();
    let _acls = ClearAcls(root.path().to_owned());
    let path = dir.join("state");
    write_private(&path, b"original").unwrap();
    chmod(
        &dir,
        &["+a", "everyone deny delete,file_inherit,only_inherit"],
    );
    let held = PrivateDir::open(&dir).unwrap();

    for result in [
        unpublished(write_private(&path, b"lost")),
        unpublished(write_private(dir.join("other"), b"lost")),
        unpublished(create_private(dir.join("other"), b"lost")),
        unpublished(held.write_private("state", "lost")),
        unpublished(held.create_private("other", "lost")),
        FileLock::acquire(dir.join("other"), LockMode::Exclusive).map(drop),
        open_private_append(dir.join("other")).map(drop),
    ] {
        assert_refusal(result, Refusal::Acl, DENIES_DELETION);
    }

    assert_eq!(names(&dir).unwrap(), ["state"]);
    assert_eq!(read_private(&path, 8).unwrap(), b"original");

    // A replacement takes nothing from the directory.
    replace_existing(&path, b"new").unwrap();
    assert!(acl(&path).unwrap().is_empty());
}

#[test]
fn a_new_file_whose_acl_is_hidden_and_denies_deletion_stays_behind_empty() {
    for denied in ["delete,readsecurity", "delete,readattr"] {
        let (root, dir) = private_dir().unwrap();
        let _acls = ClearAcls(root.path().to_owned());
        let entry = format!("everyone deny {denied},file_inherit,only_inherit");
        chmod(&dir, &["+a", &entry]);

        assert_system_denial(unpublished(write_private(dir.join("state"), b"lost")));
        chmod(&dir, &["-R", "-N"]);
        let left = names(&dir).unwrap();
        assert!(
            matches!(&left[..], [name] if is_reserved_name(name)),
            "{denied}: {left:?}"
        );
        assert_eq!(fs::metadata(dir.join(&left[0])).unwrap().len(), 0);
    }
}

#[test]
fn a_directory_that_denies_deleting_its_files_leaves_the_refusal_to_the_system() {
    let (root, dir) = private_dir().unwrap();
    let _acls = ClearAcls(root.path().to_owned());
    let path = dir.join("state");
    write_private(&path, b"original").unwrap();
    chmod(&dir, &["+a", "everyone deny delete_child"]);

    // The rename fails, and so does removing the temporary file, which holds the new contents.
    assert_system_denial(unpublished(write_private(&path, b"new")));
    assert_system_denial(unpublished(replace_existing(&path, b"new")));
    assert_system_denial(unpublished(create_private(dir.join("created"), b"new")));
    assert_eq!(read_private(&path, 8).unwrap(), b"original");
    let left: Vec<_> = names(&dir)
        .unwrap()
        .into_iter()
        .filter(|name| is_reserved_name(name))
        .collect();
    assert_eq!(left.len(), 3, "{left:?}");
    for name in left {
        assert_eq!(fs::read(dir.join(name)).unwrap(), b"new");
    }

    // So does every call that would create a lock file or a file to append to.
    let lock = dir.join("lock");
    for _ in 0..2 {
        assert_system_denial(FileLock::acquire(&lock, LockMode::Exclusive).map(drop));
        assert_system_denial(open_private_append(&lock).map(drop));
    }

    assert!(!lock.exists());
    assert!(!dir.join("created").exists());
}

#[test]
fn a_file_whose_entry_denies_deletion_is_read_but_not_replaced() {
    let (root, dir) = private_dir().unwrap();
    let _acls = ClearAcls(root.path().to_owned());
    let path = dir.join("state");
    write_private(&path, b"original").unwrap();
    chmod(&path, &["+a", "everyone deny delete"]);

    assert_eq!(read_private(&path, 8).unwrap(), b"original");
    // The system refuses the rename, not this crate.
    assert_system_denial(unpublished(write_private(&path, b"lost")));
    assert_eq!(read_private(&path, 8).unwrap(), b"original");
    assert_eq!(names(&dir).unwrap(), ["state"]);
}

#[test]
fn a_replacement_of_a_document_that_denies_deleting_it_fails_and_leaves_nothing() {
    let (root, dir) = private_dir().unwrap();
    let _acls = ClearAcls(root.path().to_owned());
    let path = dir.join("state");
    write_private(&path, b"original").unwrap();
    chmod(&path, &["+a", "everyone deny delete"]);
    let entries = acl(&path).unwrap();

    assert_system_denial(unpublished(replace_existing(&path, b"lost")));
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert_eq!(acl(&path).unwrap(), entries);
    assert_eq!(names(&dir).unwrap(), ["state"]);

    // A denial for another account does not stop the replacement, which keeps it.
    chmod(&path, &["-N"]);
    chmod(&path, &["+a", "user:nobody deny delete"]);
    let entries = acl(&path).unwrap();
    replace_existing(&path, b"new").unwrap();
    assert_eq!(acl(&path).unwrap(), entries);
}

// Checks for a refusal by this crate, which has no code from the system.
#[track_caller]
fn assert_refusal(result: io::Result<()>, reason: Refusal, message: &str) {
    assert!(
        matches!(&result, Err(e) if e.kind() == ErrorKind::PermissionDenied
            && e.raw_os_error().is_none()
            && refusal(e) == Some(reason)
            && e.to_string() == message),
        "{result:?}"
    );
}
