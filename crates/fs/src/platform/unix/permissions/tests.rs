use std::fs;

use tempfile::NamedTempFile;

use super::*;
use crate::refusal;

#[test]
fn permissions_that_change_before_the_copy_are_not_applied() {
    let source = NamedTempFile::new().unwrap();
    let target = NamedTempFile::new().unwrap();
    fs::set_permissions(source.path(), Permissions::from_mode(0o640)).unwrap();
    let original = source.as_file().metadata().unwrap();
    fs::set_permissions(source.path(), Permissions::from_mode(0o400)).unwrap();

    // A change still counts when the new mode happens to match the requested one.
    for permissions in [original.permissions(), Permissions::from_mode(0o400)] {
        let error = apply_permissions(
            target.as_file(),
            permissions,
            Some((source.as_file(), &original)),
        )
        .unwrap_err();
        assert_eq!(refusal(&error), Some(Refusal::Changed), "{error}");
        let mode = target.as_file().metadata().unwrap().mode();
        assert_eq!(mode & 0o7777, 0o600);
    }
}
