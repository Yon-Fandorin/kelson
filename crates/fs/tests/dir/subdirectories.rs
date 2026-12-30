use std::{fs, io::ErrorKind};

#[cfg(unix)]
use kelson_fs::create_private_dir;
use kelson_fs::{PrivateDir, check_private_dir};
#[cfg(unix)]
use rustix::process::geteuid;

use super::support::{listed, names, state};

#[test]
fn a_private_directory_is_created_and_opened_inside_another() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let error = dir.open_dir("sub").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound, "{error}");

    dir.create_private_dir("sub").unwrap();
    check_private_dir(path.join("sub")).unwrap();
    dir.write_private("file", "1").unwrap();
    for taken in ["sub", "file"] {
        let error = dir.create_private_dir(taken).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{taken}: {error}");
    }

    let error = dir.open_dir("file").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotADirectory, "{error}");
    for name in ["", ".", "..", "sub/x", "sub/", "~x.KFS"] {
        for error in [
            dir.create_private_dir(name).unwrap_err(),
            dir.open_dir(name).unwrap_err(),
        ] {
            assert_eq!(error.kind(), ErrorKind::InvalidInput, "{name:?}: {error}");
        }
    }

    let sub = dir.open_dir("sub").unwrap();
    // The opened directory does not depend on the one it came from.
    drop(dir);
    sub.write_private("a", "1").unwrap();
    sub.create_private_dir("deeper").unwrap();
    sub.open_dir("deeper")
        .unwrap()
        .write_private("b", "2")
        .unwrap();
    assert_eq!(listed(&sub).unwrap(), ["a", "deeper"]);
    assert_eq!(fs::read(path.join("sub/deeper/b")).unwrap(), b"2");
}

#[test]
fn a_missing_subdirectory_is_created_and_an_existing_one_is_opened() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();

    dir.open_or_create_dir("sub")
        .unwrap()
        .write_private("a", "1")
        .unwrap();
    check_private_dir(path.join("sub")).unwrap();
    let sub = dir.open_or_create_dir("sub").unwrap();
    assert_eq!(sub.read_private("a", 1).unwrap(), b"1");
    assert_eq!(names(&path).unwrap(), ["sub"]);

    dir.write_private("file", "1").unwrap();
    let error = dir.open_or_create_dir("file").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotADirectory, "{error}");
    assert_eq!(dir.read_private("file", 1).unwrap(), b"1");
    let error = dir.open_or_create_dir("sub/x").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput, "{error}");
}

#[cfg(unix)]
#[test]
fn a_subdirectory_that_is_there_is_opened_where_none_can_be_created() {
    use std::os::unix::fs::PermissionsExt;

    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    dir.create_private_dir("there").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o500)).unwrap();

    let there = dir.open_or_create_dir("there");
    let missing = dir.open_or_create_dir("missing");
    // Lets the temporary directory be removed.
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();

    there.unwrap();
    // Root can write where the mode says it cannot. The failure to create is reported, not the
    // missing directory that it leaves.
    if !geteuid().is_root() {
        let error = missing.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::PermissionDenied, "{error}");
    }
}

#[cfg(unix)]
#[test]
fn a_subdirectory_that_is_a_link_or_not_private_is_refused() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let (root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let outside = root.path().join("outside");
    create_private_dir(&outside).unwrap();
    symlink(&outside, path.join("link")).unwrap();

    assert!(dir.open_dir("link").is_err());
    let error = dir.create_private_dir("link").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{error}");

    dir.create_private_dir("shared").unwrap();
    fs::set_permissions(path.join("shared"), fs::Permissions::from_mode(0o770)).unwrap();
    let error = dir.open_dir("shared").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::PermissionDenied, "{error}");

    // `open_or_create_dir` refuses what `open_dir` refuses, and leaves it as it is.
    symlink(root.path().join("nowhere"), path.join("dangling")).unwrap();
    for name in ["link", "dangling", "shared"] {
        let refused = dir.open_dir(name).unwrap_err().kind();
        let error = dir.open_or_create_dir(name).unwrap_err();
        assert_eq!(error.kind(), refused, "{name}: {error}");
    }

    assert!(!root.path().join("nowhere").exists());
    let shared = fs::metadata(path.join("shared")).unwrap();
    assert_eq!(shared.permissions().mode() & 0o777, 0o770);

    // A rename moves the link itself.
    dir.rename_new("link", "moved").unwrap();
    assert_eq!(fs::read_link(path.join("moved")).unwrap(), outside);
    assert!(names(&outside).unwrap().is_empty());
}
