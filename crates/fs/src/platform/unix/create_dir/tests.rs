use std::{
    ffi::OsStr,
    fs::{self, File},
    io::ErrorKind,
};

use crate::{
    platform::{
        Directory,
        unix::tests::{ClearAcls, chmod},
    },
    refusal::{Refusal, refusal},
};

#[test]
fn only_a_new_directory_that_others_could_add_to_must_be_empty() {
    let dir = tempfile::tempdir().unwrap();
    let _acls = ClearAcls(dir.path());
    let directory = Directory::open(dir.path()).unwrap();

    // Only the owner can have put something here, as another call of the same user does.
    let own = dir.path().join("own");
    fs::create_dir(&own).unwrap();
    File::create(own.join("other")).unwrap();
    directory.open_new_dir(OsStr::new("own")).unwrap();

    // Stands for what another account puts there before the entry that allows it is gone.
    chmod(
        dir.path(),
        &["+a", "user:daemon allow add_file,directory_inherit"],
    );
    let shared = dir.path().join("shared");
    fs::create_dir(&shared).unwrap();
    File::create(shared.join("other")).unwrap();
    // Stands for a umask that takes the search permission, which listing the directory needs.
    chmod(&shared, &["u-x"]);
    let listed = Directory::open(&shared).unwrap().entries();
    assert_eq!(listed.unwrap_err().kind(), ErrorKind::PermissionDenied);
    let error = directory.open_new_dir(OsStr::new("shared")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    assert_eq!(refusal(&error), Some(Refusal::Changed));
}

#[test]
fn a_new_directory_that_another_account_added_to_is_not_published() {
    let dir = tempfile::tempdir().unwrap();
    let _acls = ClearAcls(dir.path());
    let directory = Directory::open(dir.path()).unwrap();
    chmod(
        dir.path(),
        &["+a", "user:daemon allow add_file,directory_inherit"],
    );
    let temporary = dir.path().join("temporary");
    fs::create_dir(&temporary).unwrap();
    // Stands for what the account puts there before the entry that allows it is gone.
    File::create(temporary.join("other")).unwrap();

    let error = directory
        .publish_new_dir(OsStr::new("temporary"), OsStr::new("state"))
        .unwrap_err();
    assert_eq!(refusal(&error), Some(Refusal::Changed));
    assert!(temporary.join("other").exists());
    assert!(!dir.path().join("state").exists());
}

#[test]
fn a_new_directory_whose_name_was_taken_meanwhile_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let directory = Directory::open(dir.path()).unwrap();
    let [taken, temporary] = ["state", "temporary"].map(|name| dir.path().join(name));
    fs::create_dir(&taken).unwrap();
    fs::create_dir(&temporary).unwrap();

    let error = directory
        .publish_new_dir(OsStr::new("temporary"), OsStr::new("state"))
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert!(!temporary.exists());
    assert!(taken.exists());
}
