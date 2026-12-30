use std::{
    fs::{self, Permissions},
    os::unix::fs::{MetadataExt, PermissionsExt},
};

use rustix::process::geteuid;
use tempfile::NamedTempFile;

use super::check_replaceable;
use crate::{Refusal, refusal};

#[test]
fn a_new_file_that_is_open_to_others_is_put_down_to_the_file_system() {
    let file = NamedTempFile::new().unwrap();
    let original = file.as_file().metadata().unwrap();
    fs::set_permissions(file.path(), Permissions::from_mode(0o644)).unwrap();
    let staged = file.as_file().metadata().unwrap();

    let error = check_replaceable(&original, &staged).unwrap_err();
    assert_eq!(refusal(&error), Some(Refusal::FileSystem), "{error}");
}

#[test]
fn replacing_a_document_of_another_user_is_rejected() {
    let Some(original) = fs::metadata("/proc/1/environ")
        .ok()
        .filter(|metadata| metadata.uid() != geteuid().as_raw())
    else {
        eprintln!("skipping the document owner check without another user's /proc/1/environ");
        return;
    };

    // The new file belongs to the process user, and the document does not.
    let staged = NamedTempFile::new().unwrap().as_file().metadata().unwrap();
    let error = check_replaceable(&original, &staged).unwrap_err();
    assert_eq!(refusal(&error), Some(Refusal::Owner));
    assert_eq!(
        error.to_string(),
        "the document belongs to another user, and a replacement would change its owner; give it \
         to the process user with `chown`"
    );
}
