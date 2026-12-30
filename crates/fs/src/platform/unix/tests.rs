//! Tests macOS ACL handling across the Unix directory, file, and replacement code. The helpers at
//! the end also serve the tests of `create_dir` and `macos::acl`.

use std::{ffi::OsStr, fs::File, io::ErrorKind, path::Path, process::Command};

use crate::{
    platform::{Access, Directory, Target},
    refusal::{Refusal, refusal},
};

#[test]
fn a_refused_new_file_can_still_be_removed() {
    let dir = tempfile::tempdir().unwrap();
    let _acls = ClearAcls(dir.path());
    chmod(
        dir.path(),
        &["+a", "everyone deny delete,file_inherit,only_inherit"],
    );
    let directory = Directory::open(dir.path()).unwrap();
    let name = OsStr::new("new");

    let mut file = directory.create(name).unwrap();
    let error = directory.make_private(name, &mut file).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    assert!(error.raw_os_error().is_none(), "{error}");
    assert_eq!(refusal(&error), Some(Refusal::Acl));

    assert!(directory.remove(name).is_err());
    directory.remove_despite_acl(name).unwrap();
}

#[test]
fn a_replacement_loses_the_entries_of_its_directory_before_it_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let _acls = ClearAcls(dir.path());
    let document = dir.path().join("state");
    File::create(&document).unwrap();
    chmod(dir.path(), &["+a", "everyone allow read,file_inherit"]);
    let target = Target::open(&document).unwrap();
    let source = target.open_existing(Access::Read).unwrap();
    let name = OsStr::new("staged");
    let mut file = target.directory.create(name).unwrap();
    let entries = |file: &File| {
        let metadata = file.metadata().unwrap();

        target.directory.read_acl(Some(name), &metadata).unwrap()
    };

    assert_eq!(entries(&file).len(), 1);

    target
        .directory
        .prepare_replacement(&source, name, &mut file)
        .unwrap();
    assert!(entries(&file).is_empty());
}

// Removes every ACL under a directory when dropped, so that an entry that denies deletion cannot
// leave the temporary directory behind.
pub struct ClearAcls<'a>(pub &'a Path);

impl Drop for ClearAcls<'_> {
    fn drop(&mut self) {
        let _ = Command::new("chmod")
            .args(["-R", "-N"])
            .arg(self.0)
            .status();
    }
}

#[track_caller]
pub fn chmod(path: &Path, change: &[&str]) {
    let status = Command::new("chmod").args(change).arg(path).status();
    assert!(
        matches!(&status, Ok(status) if status.success()),
        "{change:?} {path:?}: {status:?}"
    );
}
