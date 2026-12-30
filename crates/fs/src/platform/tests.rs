use std::{ffi::OsStr, fs};

use tempfile::tempdir;

use super::Target;
use crate::create_private;

#[test]
fn a_failed_replacement_leaves_the_destination_in_place() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    create_private(&path, b"old").unwrap();
    let target = Target::open(&path).unwrap();

    // Removing the destination ahead of the rename would lose it here.
    let result = target.directory.replace(OsStr::new("absent"), target.name);
    assert!(result.is_err());
    assert_eq!(fs::read(&path).unwrap(), b"old");
}
