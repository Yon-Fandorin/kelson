use std::{
    fs::{self, File, Permissions},
    io::ErrorKind,
    os::unix::fs::{MetadataExt, PermissionsExt},
};

use exacl::{Flag, Perm};
use kelson_fs::{copy_permissions, copy_permissions_with_mode, set_exact_permissions};

use super::support::{ClearAcls, acl, chmod};

#[test]
fn exact_permissions_clear_an_inherited_allow_and_an_explicit_deny_entry() {
    let dir = tempfile::tempdir().unwrap();
    let _acls = ClearAcls(dir.path().to_owned());
    chmod(dir.path(), &["+a", "everyone allow read,file_inherit"]);
    let path = dir.path().join("file");
    let file = File::create(&path).unwrap();
    chmod(&path, &["+a", "user:daemon deny write"]);
    let entries = acl(&path).unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry.allow && entry.flags.contains(Flag::INHERITED))
    );
    assert!(
        entries
            .iter()
            .any(|entry| !entry.allow && !entry.flags.contains(Flag::INHERITED))
    );

    set_exact_permissions(&file, Permissions::from_mode(0o640)).unwrap();
    assert!(acl(&path).unwrap().is_empty());
    assert_eq!(file.metadata().unwrap().mode() & 0o7777, 0o640);
}

#[test]
fn exact_permissions_lift_a_denial_of_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let _acls = ClearAcls(dir.path().to_owned());
    let file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    chmod(file.path(), &["+a", "everyone deny delete"]);
    assert_eq!(
        fs::remove_file(file.path()).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );

    set_exact_permissions(file.as_file(), Permissions::from_mode(0o600)).unwrap();
    assert!(acl(file.path()).unwrap().is_empty());
    file.close().unwrap();
}

#[test]
fn copying_from_a_plain_file_removes_an_inherited_allow_entry() {
    let dir = tempfile::tempdir().unwrap();
    let _acls = ClearAcls(dir.path().to_owned());
    let source = File::create(dir.path().join("document")).unwrap();
    chmod(dir.path(), &["+a", "everyone allow read,file_inherit"]);
    let path = dir.path().join("copy");
    let target = File::create(&path).unwrap();
    let inherited = acl(&path).unwrap();
    assert_eq!(inherited.len(), 1);
    assert!(inherited[0].allow && inherited[0].flags.contains(Flag::INHERITED));
    assert!(inherited[0].perms.contains(Perm::READ));

    copy_permissions(&source, &target).unwrap();
    assert!(acl(&path).unwrap().is_empty());

    let next = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    assert_eq!(acl(next.path()).unwrap(), inherited);
    copy_permissions_with_mode(&source, next.as_file(), Permissions::from_mode(0o400)).unwrap();
    assert!(acl(next.path()).unwrap().is_empty());
    assert_eq!(next.as_file().metadata().unwrap().mode() & 0o7777, 0o400);
}

#[test]
fn reducing_the_group_bits_keeps_allow_and_deny_entries_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let _acls = ClearAcls(dir.path().to_owned());
    let path = dir.path().join("document");
    let source = File::create(&path).unwrap();
    source
        .set_permissions(Permissions::from_mode(0o660))
        .unwrap();
    chmod(&path, &["+a", "user:daemon deny write"]);
    chmod(&path, &["+a", "everyone allow read"]);
    let entries = acl(&path).unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().any(|entry| entry.allow));
    assert!(entries.iter().any(|entry| !entry.allow));

    let target = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    copy_permissions_with_mode(&source, target.as_file(), Permissions::from_mode(0o600)).unwrap();
    assert_eq!(acl(target.path()).unwrap(), entries);
    assert_eq!(target.as_file().metadata().unwrap().mode() & 0o7777, 0o600);
}

#[test]
fn copying_keeps_entries_inherited_from_another_directory() {
    let dir = tempfile::tempdir().unwrap();
    let _acls = ClearAcls(dir.path().to_owned());
    let parent = dir.path().join("originals");
    fs::create_dir(&parent).unwrap();
    chmod(&parent, &["+a", "user:daemon allow read,file_inherit"]);
    let path = parent.join("document");
    let source = File::create(&path).unwrap();
    let entries = acl(&path).unwrap();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].flags.contains(Flag::INHERITED));

    let copy = dir.path().join("copy");
    let target = File::create(&copy).unwrap();
    fs::rename(&path, parent.join("renamed")).unwrap();
    fs::hard_link(&copy, dir.path().join("alias")).unwrap();

    copy_permissions(&source, &target).unwrap();
    assert_eq!(acl(&copy).unwrap(), entries);
}

#[test]
fn a_copied_denial_of_deletion_protects_the_target_too() {
    let dir = tempfile::tempdir().unwrap();
    let _acls = ClearAcls(dir.path().to_owned());
    let path = dir.path().join("document");
    let source = File::create(&path).unwrap();
    chmod(&path, &["+a", "everyone deny delete"]);
    let copy = dir.path().join("copy");
    let target = File::create(&copy).unwrap();

    copy_permissions(&source, &target).unwrap();
    assert_eq!(acl(&copy).unwrap(), acl(&path).unwrap());
    assert_eq!(
        fs::rename(&copy, dir.path().join("new"))
            .unwrap_err()
            .kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(
        fs::remove_file(&copy).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}
