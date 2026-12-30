use std::fs::File;

use super::*;
use crate::{
    platform::unix::tests::{ClearAcls, chmod},
    refusal,
};

#[test]
fn a_path_that_no_longer_names_the_opened_entry_is_rejected() {
    let opened = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();

    let opened = opened.path().metadata().unwrap();
    let error = read_acl(other.path(), &opened).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    assert_eq!(refusal(&error), Some(Refusal::Changed));
    assert_eq!(
        error.to_string(),
        "the path led to another file during the ACL check; try again"
    );
}

#[test]
fn an_error_of_the_acl_library_keeps_the_code_of_the_system_and_names_no_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state");
    File::create(&path).unwrap();
    let _acls = ClearAcls(dir.path());
    chmod(&path, &["+a", "everyone deny readsecurity"]);

    let error = read_entries(&path).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    assert_eq!(error.raw_os_error(), Some(Errno::ACCESS.raw_os_error()));
    assert!(!error.to_string().contains("state"), "{error}");

    let error = read_entries(&dir.path().join("gone")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(!error.to_string().contains("gone"), "{error}");
}

#[test]
fn only_the_file_that_was_opened_gets_another_acl() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state");
    File::create(&path).unwrap();
    let other = File::create(dir.path().join("other"))
        .unwrap()
        .metadata()
        .unwrap();
    let _acls = ClearAcls(dir.path());
    chmod(&path, &["+a", "everyone deny delete"]);

    // The path names another file than the one given.
    let error = write_acl(&path, &other, &[]).unwrap_err();
    assert_eq!(refusal(&error), Some(Refusal::Changed));
    assert_eq!(read_entries(&path).unwrap().len(), 1);
}

#[test]
fn lifting_a_denial_of_deletion_keeps_every_other_permission() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state");
    let opened = File::create(&path).unwrap().metadata().unwrap();
    let _acls = ClearAcls(dir.path());
    chmod(&path, &["+a", "user:daemon deny delete"]);
    chmod(&path, &["+a", "user:nobody deny read,delete"]);
    chmod(&path, &["+a", "user:daemon allow read,delete"]);
    let mut expected = read_entries(&path).unwrap();

    lift_delete_denials(&path, &opened).unwrap();

    // The first entry denied nothing else.
    expected.retain(|entry| entry.allow || entry.name == "nobody");
    for entry in expected.iter_mut().filter(|entry| !entry.allow) {
        entry.perms = Perm::READ;
    }

    assert_eq!(read_entries(&path).unwrap(), expected);
}

#[test]
fn only_a_denial_that_reaches_a_new_directory_keeps_it_in_place() {
    for (entry, expected) in [
        ("everyone deny delete_child", true),
        ("everyone deny delete,directory_inherit", true),
        ("everyone deny delete,directory_inherit,only_inherit", true),
        // macOS puts this entry on the default folders of a home directory.
        ("group:everyone deny delete", false),
        ("everyone deny delete,file_inherit,only_inherit", false),
        (
            "everyone allow delete,delete_child,directory_inherit",
            false,
        ),
        ("everyone deny writesecurity,directory_inherit", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let _acls = ClearAcls(dir.path());
        chmod(dir.path(), &["+a", entry]);

        let entries = read_entries(dir.path()).unwrap();
        assert_eq!(
            keeps_new_directories_in_place(&entries),
            expected,
            "{entry}"
        );
    }
}
