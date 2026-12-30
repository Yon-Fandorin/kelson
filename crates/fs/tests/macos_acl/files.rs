use std::{fs, io::Write};

use kelson_fs::{
    FileLock, LockMode, PrivateDir, check_private_dir, create_private, create_private_dir,
    open_private_append, private_metadata, private_sidecar_metadata, read_private,
    replace_existing, write_private,
};

use super::support::{
    ClearAcls, acl, assert_denials_only, assert_system_denial, chmod, names, private_dir,
    unpublished,
};

#[test]
fn entries_that_allow_access_leave_existing_files_and_directories_usable() {
    let (root, dir) = private_dir().unwrap();
    let _acls = ClearAcls(root.path().to_owned());
    let path = dir.join("state");
    write_private(&path, b"old").unwrap();
    chmod(&path, &["+a", "everyone allow read,write"]);
    chmod(
        &dir,
        &["+a", "everyone allow list,search,add_file,delete_child"],
    );
    let entries = acl(&path).unwrap();

    check_private_dir(&dir).unwrap();
    assert_eq!(private_metadata(&path).unwrap().len(), 3);
    assert_eq!(private_sidecar_metadata(&path).unwrap().len(), 3);
    assert_eq!(read_private(&path, 3).unwrap(), b"old");
    drop(FileLock::acquire(&path, LockMode::Exclusive).unwrap());
    open_private_append(&path).unwrap().write_all(b"+").unwrap();
    let held = PrivateDir::open(&dir).unwrap();
    assert_eq!(held.read_private("state", 4).unwrap(), b"old+");
    drop(held.lock("state", LockMode::Shared).unwrap());
    held.open_private_append("state")
        .unwrap()
        .write_all(b"+")
        .unwrap();
    assert_eq!(read_private(&path, 5).unwrap(), b"old++");
    assert_eq!(acl(&path).unwrap(), entries);

    // A write puts a new file in place, which takes nothing from the old one.
    write_private(&path, b"new").unwrap();
    assert!(acl(&path).unwrap().is_empty());
    chmod(&path, &["+a", "everyone allow read"]);
    held.write_private("state", "six").unwrap();
    assert!(acl(&path).unwrap().is_empty());
}

#[test]
fn new_private_files_and_directories_get_no_entry_that_allows_access() {
    let (root, dir) = private_dir().unwrap();
    let _acls = ClearAcls(root.path().to_owned());
    for entry in [
        "everyone allow read,write,execute,delete,append,file_inherit,directory_inherit",
        "user:daemon allow read,file_inherit,only_inherit",
        "everyone deny writesecurity,file_inherit,directory_inherit",
    ] {
        chmod(&dir, &["+a", entry]);
    }

    let own = acl(&dir).unwrap();

    write_private(dir.join("written"), b"data").unwrap();
    create_private(dir.join("created"), b"data").unwrap();
    drop(open_private_append(dir.join("appended")).unwrap());
    drop(FileLock::acquire(dir.join("locked"), LockMode::Exclusive).unwrap());
    create_private_dir(dir.join("made")).unwrap();
    let held = PrivateDir::open(&dir).unwrap();
    held.write_private("held-written", "data").unwrap();
    held.create_private("held-created", "data").unwrap();
    drop(held.open_private_append("held-appended").unwrap());
    drop(held.lock("held-locked", LockMode::Exclusive).unwrap());
    held.create_private_dir("held-made").unwrap();

    let made = names(&dir).unwrap();
    assert_eq!(made.len(), 10, "{made:?}");
    for name in made {
        assert_denials_only(&dir.join(name));
    }

    // A file that another program makes in a new directory gets no access either.
    for name in ["made", "held-made"] {
        let other = dir.join(name).join("other");
        fs::write(&other, b"data").unwrap();
        assert_denials_only(&other);
    }

    assert_eq!(acl(&dir).unwrap(), own);
}

#[test]
fn entries_that_only_deny_access_stay_on_private_files() {
    let (root, dir) = private_dir().unwrap();
    let _acls = ClearAcls(root.path().to_owned());
    let path = dir.join("state");
    write_private(&path, b"old").unwrap();
    // macOS puts the first entry on the default folders of a home directory.
    chmod(&dir, &["+a", "group:everyone deny delete"]);
    chmod(&path, &["+a", "everyone deny writesecurity"]);

    check_private_dir(&dir).unwrap();
    assert_eq!(private_metadata(&path).unwrap().len(), 3);
    assert_eq!(private_sidecar_metadata(&path).unwrap().len(), 3);
    assert_eq!(read_private(&path, 3).unwrap(), b"old");
    drop(FileLock::acquire(&path, LockMode::Exclusive).unwrap());
    assert_eq!(acl(&path).unwrap().len(), 1);

    // The new file takes no entry from the old one.
    write_private(&path, b"new").unwrap();
    assert_eq!(read_private(&path, 3).unwrap(), b"new");
    assert!(acl(&path).unwrap().is_empty());
}

#[test]
fn a_replacement_gets_the_acl_of_its_document_and_nothing_from_the_directory() {
    let (root, dir) = private_dir().unwrap();
    let _acls = ClearAcls(root.path().to_owned());
    let listed = dir.join("listed");
    let plain = dir.join("plain");
    write_private(&listed, b"old").unwrap();
    write_private(&plain, b"old").unwrap();
    // An allow entry stands before a deny entry of the same account, so a change of order shows.
    // `chmod` adds no inherited entry to a list that is out of order, so that one comes first.
    chmod(&listed, &["+ai", "user:nobody allow readattr"]);
    chmod(&listed, &["+a", "user:daemon allow read"]);
    chmod(&listed, &["+a#", "1", "user:daemon deny read"]);
    chmod(&dir, &["+a", "everyone allow read,file_inherit"]);
    chmod(&dir, &["+a", "everyone deny writeattr,file_inherit"]);
    let entries = acl(&listed).unwrap();
    assert_eq!(entries.len(), 3, "{entries:?}");

    for (path, expected) in [(&listed, entries), (&plain, Vec::new())] {
        replace_existing(path, b"new").unwrap();
        assert_eq!(fs::read(path).unwrap(), b"new");
        assert_eq!(acl(path).unwrap(), expected, "{path:?}");
    }

    assert_eq!(names(&dir).unwrap(), ["listed", "plain"]);
}

#[test]
fn a_denial_of_reading_an_acl_stops_only_a_file_that_is_being_made() {
    let (root, dir) = private_dir().unwrap();
    let _acls = ClearAcls(root.path().to_owned());
    let path = dir.join("state");
    write_private(&path, b"old").unwrap();

    // The ACL of what exists is not read.
    for permission in ["readsecurity", "readattr"] {
        let entry = format!("everyone deny {permission}");
        chmod(&path, &["+a", &entry]);
        chmod(&dir, &["+a", &entry]);
        check_private_dir(&dir).unwrap();
        PrivateDir::open(&dir).unwrap();
        assert_eq!(private_metadata(&path).unwrap().len(), 3);
        assert_eq!(read_private(&path, 3).unwrap(), b"old");
        chmod(&path, &["-N"]);
        chmod(&dir, &["-N"]);
    }

    // The ACL of a new file is read, to take from it the entries that allow access.
    chmod(
        &dir,
        &["+a", "everyone deny readsecurity,file_inherit,only_inherit"],
    );
    assert_system_denial(unpublished(write_private(&path, b"new")));
    assert_eq!(names(&dir).unwrap(), ["state"]);
}
