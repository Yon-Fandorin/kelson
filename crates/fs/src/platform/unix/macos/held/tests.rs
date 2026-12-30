use super::*;
use crate::{platform::unix::macos::read_acl, refusal};

#[test]
fn a_file_that_cannot_be_found_is_not_reported_as_a_missing_directory() {
    let dir = tempfile::tempdir().unwrap();
    let handle = File::open(dir.path()).unwrap();
    let opened = handle.metadata().unwrap();

    let name = Some(OsStr::new("gone"));
    let error = at_held_path(&handle, name, |path| read_acl(path, &opened)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    assert_eq!(refusal(&error), Some(Refusal::Changed));
    assert_eq!(
        error.to_string(),
        "could not find the open private file to change its ACL"
    );
}
