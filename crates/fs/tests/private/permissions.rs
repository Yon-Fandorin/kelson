#![cfg(unix)]

use std::{
    fs::{self, Permissions},
    io::ErrorKind,
    os::unix::fs::{MetadataExt, PermissionsExt, chown},
    path::Path,
    process::Command,
};

use kelson_fs::{
    FileLock, LockMode, PrivateDir, Refusal, check_private_dir, create_private,
    open_private_append, private_metadata, private_sidecar_metadata, read_private,
    replace_existing, write_private,
};
use rustix::process::{geteuid, getgroups};
use tempfile::tempdir;

use super::support::{assert_private_access_denied, assert_refusal, private_dir, unpublished};

#[test]
fn only_write_access_by_others_disqualifies_a_directory() {
    let (_root, dir) = private_dir().unwrap();
    assert_eq!(dir.metadata().unwrap().mode() & 0o777, 0o700);
    let path = dir.join("sidecar");
    create_private(&path, b"data").unwrap();

    for mode in [0o755, 0o711] {
        fs::set_permissions(&dir, Permissions::from_mode(mode)).unwrap();
        let result = check_private_dir(&dir);
        assert!(result.is_ok(), "mode {mode:o}: {result:?}");
        assert_eq!(private_sidecar_metadata(&path).unwrap().len(), 4);
    }

    for mode in [0o720, 0o702] {
        fs::set_permissions(&dir, Permissions::from_mode(mode)).unwrap();
        let result = check_private_dir(&dir);
        assert!(
            matches!(&result, Err(e) if e.kind() == ErrorKind::PermissionDenied),
            "mode {mode:o}: {result:?}"
        );
        let result = private_sidecar_metadata(&path);
        assert!(
            matches!(&result, Err(e) if e.kind() == ErrorKind::PermissionDenied),
            "mode {mode:o}: {result:?}"
        );
        assert_eq!(private_metadata(&path).unwrap().len(), 4);
    }
}

#[test]
fn a_directory_owned_by_another_user_is_not_private() {
    let system = Path::new("/");
    let metadata = system.metadata().unwrap();
    // Only the owner check may reject the directory, so others must not be able to write to it.
    if metadata.uid() == geteuid().as_raw() || metadata.mode() & 0o022 != 0 {
        eprintln!(
            "skipping the directory owner check: / must belong to another user and deny writes"
        );
        return;
    }

    assert_refusal(
        check_private_dir(system),
        Refusal::Owner,
        "the private directory belongs to another user; give it to the process user with `chown`",
    );
}

#[test]
fn existing_permissions_are_never_repaired() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    write_private(&path, b"old").unwrap();

    // Each mode sets one permission bit of the group or of others.
    for mode in [0o640, 0o620, 0o610, 0o604, 0o602, 0o601] {
        fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();

        assert_private_access_denied(&path);
        let result = private_sidecar_metadata(&path);
        assert!(
            matches!(&result, Err(e) if e.kind() == ErrorKind::PermissionDenied),
            "mode {mode:o}: {result:?}"
        );
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(path.metadata().unwrap().mode() & 0o777, mode);
    }
}

#[test]
fn existing_private_files_may_be_read_only_or_have_special_bits() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    write_private(&path, b"old").unwrap();
    fs::set_permissions(&path, Permissions::from_mode(0o400)).unwrap();
    assert_eq!(read_private(&path, 3).unwrap(), b"old");
    write_private(&path, b"new").unwrap();
    assert_eq!(path.metadata().unwrap().mode() & 0o7777, 0o600);

    // Some platforms refuse the sticky bit on a regular file.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let bits = [0o4000, 0o2000, 0o1000];
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let bits = [0o4000, 0o2000];
    for bit in bits {
        let mode = 0o600 | bit;
        fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
        // A permission change can drop a special bit without an error.
        assert_eq!(path.metadata().unwrap().mode() & 0o7777, mode);
        assert_eq!(read_private(&path, 3).unwrap(), b"new");
        assert_eq!(private_metadata(&path).unwrap().len(), 3);
        assert_eq!(private_sidecar_metadata(&path).unwrap().len(), 3);
        drop(FileLock::acquire(&path, LockMode::Exclusive).unwrap());
        drop(open_private_append(&path).unwrap());
    }

    for bit in [0o4000, 0o2000, 0o1000] {
        fs::set_permissions(&dir, Permissions::from_mode(0o700 | bit)).unwrap();
        check_private_dir(&dir).unwrap();
        let held = PrivateDir::open(&dir).unwrap();
        assert_eq!(held.read_private("state", 3).unwrap(), b"new", "{bit:o}");
    }
}

// Each case also runs the command that the message gives, to show that it is enough.
#[test]
fn a_refusal_of_permission_bits_names_them_and_the_command_that_fixes_them() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    write_private(&path, b"old").unwrap();

    for (mode, message) in [
        (
            0o640,
            "other users can access the private file; run `chmod 600` on it",
        ),
        // A special bit changes nothing about the refusal.
        (
            0o4640,
            "other users can access the private file; run `chmod 600` on it",
        ),
    ] {
        fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
        assert_refusal(read_private(&path, 3).map(drop), Refusal::Mode, message);
        chmod(&path, &["600"]);
        assert_eq!(read_private(&path, 3).unwrap(), b"old");
    }

    fs::set_permissions(&dir, Permissions::from_mode(0o720)).unwrap();
    assert_refusal(
        check_private_dir(&dir),
        Refusal::Mode,
        "other users can write to the private directory; run `chmod go-w` on it",
    );
    chmod(&dir, &["go-w"]);
    check_private_dir(&dir).unwrap();
}

#[test]
fn a_refused_replacement_names_what_the_new_file_would_change() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("document");
    write_private(&path, b"old").unwrap();

    let group = path.metadata().unwrap().gid();
    let Some(other) = getgroups()
        .unwrap()
        .into_iter()
        .map(|other| other.as_raw())
        .find(|&other| other != group)
    else {
        eprintln!("skipping the document group check without a second group");
        return;
    };

    chown(&path, None, Some(other)).unwrap();
    assert_refusal(
        unpublished(replace_existing(&path, b"lost")),
        Refusal::Group,
        "a new file in the document's directory would belong to another group; \
         before you give the document that group with `chgrp`, check who would then be able to \
         read it",
    );
    chown(&path, None, Some(group)).unwrap();
    replace_existing(&path, b"newer").unwrap();
}

#[test]
fn a_denial_by_the_system_keeps_the_message_of_the_system() {
    if geteuid().is_root() {
        eprintln!("skipping the system denial check, because root can open any file");
        return;
    }

    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    write_private(&path, b"old").unwrap();
    fs::set_permissions(&path, Permissions::from_mode(0o000)).unwrap();

    let error = read_private(&path, 3).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    assert!(error.raw_os_error().is_some(), "{error}");
}

// Runs `chmod` to change the mode of `path`.
#[track_caller]
fn chmod(path: &Path, change: &[&str]) {
    let status = Command::new("chmod").args(change).arg(path).status();
    assert!(
        matches!(&status, Ok(status) if status.success()),
        "{change:?} {path:?}: {status:?}"
    );
}
