//! Windows sharing, ownership and access checks for private files and directories.

use std::{
    fs::{self, OpenOptions},
    io::ErrorKind,
    os::windows::fs::OpenOptionsExt,
    process::Command,
    time::{Duration, Instant},
};

use kelson_fs::{
    check_private_dir, private_metadata, private_sidecar_metadata, replace_existing, write_private,
};
use tempfile::tempdir;
use windows_permissions::{
    LocalBox, SecurityDescriptor,
    constants::{SeObjectType::SE_FILE_OBJECT, SecurityInformation as Info},
    utilities::current_process_sid,
    wrappers::{GetSecurityDescriptorDacl, SetSecurityInfo},
};
use windows_sys::Win32::{
    Foundation::{ERROR_SHARING_VIOLATION, GENERIC_READ, GENERIC_WRITE},
    Storage::FileSystem::{DELETE, FILE_FLAG_BACKUP_SEMANTICS, WRITE_DAC, WRITE_OWNER},
};

use super::support::{assert_private_access_denied, private_dir, unpublished};

#[test]
fn a_directory_open_retries_a_sharing_violation_as_a_lock_open_does() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("made");
    fs::create_dir(&path).unwrap();
    // A move holds such a handle until it has given the directory its name.
    let _publisher = OpenOptions::new()
        .access_mode(DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(&path)
        .unwrap();

    let started = Instant::now();
    let error = check_private_dir(&path).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(ERROR_SHARING_VIOLATION as i32));
    // The delays between the attempts add up to this.
    assert!(started.elapsed() >= Duration::from_millis(7));
}

#[test]
fn a_directory_with_an_inherited_dacl_is_not_private() {
    // A private parent makes the inherited DACL grant access only to the process user.
    let (_root, parent) = private_dir().unwrap();
    let dir = parent.join("data");
    fs::create_dir(&dir).unwrap();
    // An elevated process may create group-owned directories by default, and the owner check would
    // then reject the directory before the DACL check.
    let mut handle = OpenOptions::new()
        .access_mode(WRITE_OWNER)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(&dir)
        .unwrap();
    let user = current_process_sid().unwrap();
    SetSecurityInfo(
        &mut handle,
        SE_FILE_OBJECT,
        Info::Owner,
        Some(&user),
        None,
        None,
        None,
    )
    .unwrap();
    drop(handle);

    let path = dir.join("sidecar");
    write_private(&path, b"data").unwrap();

    for error in [
        check_private_dir(&dir).unwrap_err(),
        private_sidecar_metadata(&path).unwrap_err(),
    ] {
        assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    }
}

#[test]
fn only_sidecars_accept_a_private_inherited_dacl() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("sidecar");
    // Like SQLite, this takes the token's default owner, which can be the Administrators group
    // when elevated.
    fs::write(&path, b"inherited").unwrap();

    assert_eq!(private_sidecar_metadata(&path).unwrap().len(), 9);
    assert_eq!(
        private_metadata(&path).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert_private_access_denied(&path);
}

#[test]
fn a_sidecar_that_system_owns_is_accepted() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("sidecar");
    write_private(&path, b"data").unwrap();
    // Only a process with the right to set any owner can give a file to SYSTEM.
    let given = Command::new("icacls")
        .arg(&path)
        .args(["/setowner", "*S-1-5-18"])
        .status();
    if !matches!(&given, Ok(status) if status.success()) {
        eprintln!("skipping the SYSTEM owner check without the right to set an owner: {given:?}");
        return;
    }

    assert_eq!(private_sidecar_metadata(&path).unwrap().len(), 4);
    assert_eq!(
        private_metadata(&path).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}

#[test]
fn private_operations_reject_a_dacl_that_allows_other_users() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    write_private(&path, b"original").unwrap();
    assert!(private_sidecar_metadata(&path).is_ok());
    let mut file = OpenOptions::new()
        .access_mode(GENERIC_READ | GENERIC_WRITE | WRITE_DAC)
        .open(&path)
        .unwrap();
    let public: LocalBox<SecurityDescriptor> = "D:P(A;;FA;;;OW)(A;;FR;;;WD)".parse().unwrap();
    let dacl = GetSecurityDescriptorDacl(&public).unwrap().unwrap();
    SetSecurityInfo(
        &mut file,
        SE_FILE_OBJECT,
        Info::Dacl | Info::ProtectedDacl,
        None,
        None,
        Some(dacl),
        None,
    )
    .unwrap();
    drop(file);

    assert_private_access_denied(&path);
    let result = unpublished(replace_existing(&path, b"lost"));
    assert!(
        matches!(&result, Err(e) if e.kind() == ErrorKind::PermissionDenied),
        "{result:?}"
    );
    assert_eq!(
        private_sidecar_metadata(&path).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}
