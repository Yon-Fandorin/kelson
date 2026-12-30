use std::{fs, io::ErrorKind};

use super::*;
use crate::refusal;

#[test]
fn a_private_mode_file_of_another_user_is_rejected() {
    // Its metadata is readable without access to the file. The mode passes the permission
    // check, so only the owner check can reject it.
    let Some(metadata) = fs::metadata("/proc/1/environ")
        .ok()
        .filter(|metadata| metadata.uid() != geteuid().as_raw())
    else {
        eprintln!("skipping the file owner check without another user's /proc/1/environ");
        return;
    };

    assert_eq!(metadata.mode() & 0o7077, 0);

    let error = check_permissions(&metadata).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    assert_eq!(refusal(&error), Some(Refusal::Owner));
    assert_eq!(
        error.to_string(),
        "the private file belongs to another user; give it to the process user with `chown`"
    );
}
