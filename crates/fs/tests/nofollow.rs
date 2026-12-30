//! Directory walks from the root and from an open directory.

#![cfg(unix)]

use std::{
    fs::{self, File, Permissions},
    io::ErrorKind,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
};

use kelson_fs::{Refusal, open_dir_nofollow, open_dir_nofollow_at, refusal};
use rustix::fs::Dir;
use tempfile::tempdir;

#[test]
fn only_the_destination_needs_list_permission() {
    let root = tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let dir = File::open(&base).unwrap();
    let middle = base.join("middle");
    let last = middle.join("last");
    fs::create_dir_all(&last).unwrap();
    fs::write(last.join("item"), []).unwrap();
    fs::set_permissions(&middle, Permissions::from_mode(0o100)).unwrap();

    let absolute = open_dir_nofollow(&last);
    let relative = open_dir_nofollow_at(&dir, "./middle//last/.");
    fs::set_permissions(&middle, Permissions::from_mode(0o700)).unwrap();

    for result in [absolute, relative] {
        let mut entries = Dir::new(result.unwrap()).unwrap();
        assert!(entries.any(|entry| entry.unwrap().file_name() == c"item"));
    }
}

#[test]
fn an_empty_path_reopens_the_held_directory_with_its_own_position() {
    let root = tempdir().unwrap();
    let path = root.path().join("first");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("item"), []).unwrap();
    let dir = File::open(&path).unwrap();
    fs::rename(&path, root.path().join("moved")).unwrap();

    let reopened = open_dir_nofollow_at(&dir, "").unwrap();
    for file in [dir, reopened] {
        let entries = Dir::new(file).unwrap();
        let items = entries.filter(|entry| entry.as_ref().unwrap().file_name() == c"item");
        assert_eq!(items.count(), 1);
    }
}

#[test]
fn a_link_at_any_step_is_refused_even_with_a_trailing_slash() {
    let root = tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let dir = File::open(&base).unwrap();
    fs::create_dir_all(base.join("real/sub")).unwrap();
    symlink("real", base.join("link")).unwrap();
    symlink("missing", base.join("dangling")).unwrap();

    for path in [
        "link",
        "link/",
        "link/.",
        "link/sub",
        "dangling",
        "dangling/sub",
    ] {
        for result in [
            open_dir_nofollow(base.join(path)),
            open_dir_nofollow_at(&dir, path),
        ] {
            let error = result.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput, "{path}: {error}");
            assert_eq!(refusal(&error), Some(Refusal::Symlink), "{path}: {error}");
        }
    }

    let error = open_dir_nofollow(base.join("link/..")).unwrap_err();
    assert_eq!(refusal(&error), Some(Refusal::Symlink));
}

#[test]
fn path_rules_are_checked_before_lookup() {
    let dir = open_dir_nofollow("/").unwrap();
    assert_eq!(
        dir.metadata().unwrap().ino(),
        fs::metadata("/").unwrap().ino()
    );

    for result in [
        open_dir_nofollow(""),
        open_dir_nofollow("."),
        open_dir_nofollow("relative"),
        open_dir_nofollow_at(&dir, "/"),
        open_dir_nofollow_at(&dir, ".."),
        open_dir_nofollow_at(&dir, "absent/../child"),
    ] {
        let error = result.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert_eq!(refusal(&error), Some(Refusal::InvalidName));
    }
}

#[test]
fn ordinary_lookup_errors_keep_the_system_code() {
    let root = tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let dir = File::open(&base).unwrap();
    fs::write(base.join("file"), []).unwrap();

    for (name, kind) in [
        ("missing", ErrorKind::NotFound),
        ("file", ErrorKind::NotADirectory),
        ("file/child", ErrorKind::NotADirectory),
    ] {
        for result in [
            open_dir_nofollow(base.join(name)),
            open_dir_nofollow_at(&dir, name),
        ] {
            let error = result.unwrap_err();
            assert_eq!(error.kind(), kind, "{name}: {error}");
            assert!(error.raw_os_error().is_some(), "{name}: {error}");
            assert_eq!(refusal(&error), None, "{name}: {error}");
        }
    }
}
