//! Checks file identity and link counts without reading file contents.

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{fs, io::ErrorKind};

use kelson_fs::{create_private, private_metadata, private_sidecar_metadata};
use tempfile::tempdir;

use super::support::private_dir;

#[test]
fn private_metadata_describes_the_existing_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    assert_eq!(
        private_metadata(&path).unwrap_err().kind(),
        ErrorKind::NotFound
    );

    create_private(&path, b"content").unwrap();
    let metadata = private_metadata(&path).unwrap();
    assert!(metadata.is_file());
    assert_eq!(metadata.len(), 7);
    #[cfg(unix)]
    assert_eq!(metadata.ino(), path.metadata().unwrap().ino());
}

#[test]
fn metadata_checks_reject_a_file_with_a_second_hard_link() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    create_private(&path, b"private").unwrap();
    assert_eq!(private_sidecar_metadata(&path).unwrap().len(), 7);

    fs::hard_link(&path, dir.join("alias")).unwrap();
    assert_eq!(
        private_metadata(&path).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        private_sidecar_metadata(&path).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
}
