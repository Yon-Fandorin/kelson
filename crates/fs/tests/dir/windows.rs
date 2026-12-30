use std::{fs, io::ErrorKind};

use kelson_fs::{LockMode, PrivateDir, create_private_dir};
use tempfile::tempdir;

use super::support::{junction, listed, names, state, unpublished};

#[test]
fn an_open_directory_and_its_ancestors_cannot_be_moved() {
    let root = tempdir().unwrap();
    let parent = root.path().join("parent");
    fs::create_dir(&parent).unwrap();
    let path = parent.join("state");
    create_private_dir(&path).unwrap();
    let dir = PrivateDir::open(&path).unwrap();

    assert!(fs::rename(&path, parent.join("moved")).is_err());
    assert!(fs::rename(&parent, root.path().join("moved")).is_err());
    assert!(fs::remove_dir(&path).is_err());

    // Only the directories are held, so another program can still delete a file in them.
    dir.write_private("a", "1").unwrap();
    fs::remove_file(path.join("a")).unwrap();
    assert_eq!(
        dir.read_private("a", 1).unwrap_err().kind(),
        ErrorKind::NotFound
    );

    drop(dir);
    fs::rename(&parent, root.path().join("moved")).unwrap();
}

#[test]
fn a_link_among_the_ancestors_is_resolved_when_the_directory_is_opened() {
    let root = tempdir().unwrap();
    let [first, second] = ["first", "second"].map(|name| {
        let parent = root.path().join(name);
        fs::create_dir(&parent).unwrap();
        create_private_dir(parent.join("state")).unwrap();

        parent
    });

    let link = root.path().join("link");
    junction(&link, &first);
    let dir = PrivateDir::open(link.join("state")).unwrap();

    fs::remove_dir(&link).unwrap();
    junction(&link, &second);
    dir.write_private("a", "1").unwrap();

    assert_eq!(names(&first.join("state")).unwrap(), ["a"]);
    assert!(names(&second.join("state")).unwrap().is_empty());

    assert_eq!(listed(&dir).unwrap(), ["a"]);
    dir.create_private_dir("sub").unwrap();
    dir.open_dir("sub")
        .unwrap()
        .write_private("b", "1")
        .unwrap();
    dir.rename_new("a", "c").unwrap();
    assert_eq!(names(&first.join("state")).unwrap(), ["c", "sub"]);
    assert!(names(&second.join("state")).unwrap().is_empty());
}

#[test]
fn an_open_subdirectory_holds_its_parent_after_the_parent_is_dropped() {
    let (root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    dir.create_private_dir("sub").unwrap();
    let sub = dir.open_dir("sub").unwrap();

    let held = dir.rename_new("sub", "other").map_err(unpublished);
    assert!(held.is_err(), "{held:?}");
    drop(dir);
    assert!(fs::rename(path.join("sub"), path.join("other")).is_err());
    assert!(fs::rename(&path, root.path().join("moved")).is_err());

    drop(sub);
    fs::rename(&path, root.path().join("moved")).unwrap();
}

#[test]
fn links_are_refused_and_only_a_link_to_a_file_is_removed() {
    use std::os::windows::fs::symlink_file;

    use windows_sys::Win32::Foundation::ERROR_PRIVILEGE_NOT_HELD;

    let (root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let elsewhere = root.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    junction(&path.join("junction"), &elsewhere);
    let alias = root.path().join("alias");
    junction(&alias, &path);

    assert!(PrivateDir::open(&alias).is_err());
    assert!(dir.read_private("junction", 1).is_err());
    assert!(dir.lock("junction", LockMode::Shared).is_err());
    assert!(dir.remove_file("junction").is_err());
    assert!(path.join("junction").is_dir());

    // A directory that was not made private inherits a DACL that is not protected.
    fs::create_dir(path.join("plain")).unwrap();
    for name in ["junction", "plain"] {
        let refused = dir.open_dir(name).unwrap_err().kind();
        let error = dir.open_or_create_dir(name).unwrap_err();
        assert_eq!(error.kind(), refused, "{name}: {error}");
    }

    assert!(names(&elsewhere).unwrap().is_empty());

    dir.write_private("a", "1").unwrap();
    match symlink_file(path.join("a"), path.join("link")) {
        Err(error) if error.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD as i32) => {
            eprintln!("skipping the file link checks without Windows symlink privileges");
            return;
        },
        result => result.unwrap(),
    }

    assert!(dir.read_private("link", 1).is_err());
    dir.remove_file("link").unwrap();
    assert!(!path.join("link").is_symlink());
    assert_eq!(dir.read_private("a", 1).unwrap(), b"1");
}
