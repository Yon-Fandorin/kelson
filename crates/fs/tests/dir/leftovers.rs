use std::{fs, io::ErrorKind};

use kelson_fs::{LockMode, PrivateDir};

#[cfg(windows)]
use super::support::junction;
use super::support::{names, open_results, state};

#[test]
fn a_leftover_temporary_file_can_only_be_removed() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();

    for name in ["~A1B2C3D.KFS", "~a1b2c3d.kfs"] {
        fs::write(path.join(name), b"partial").unwrap();
        for result in open_results(&dir, name) {
            let error = result.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput, "{name}: {error}");
        }

        dir.remove_file(name).unwrap();
    }

    assert!(names(&path).unwrap().is_empty());
}

#[test]
fn leftover_files_and_empty_directories_are_removed_and_other_names_stay() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let guard = dir.lock("lock", LockMode::Exclusive).unwrap();
    dir.write_private("a", "1").unwrap();
    dir.create_private_dir("sub").unwrap();
    for name in [
        "state.KFS",
        "~state.KFS.bak",
        "~A1B2C3D.KFS",
        "~c4d5e6f.kfs",
    ] {
        fs::write(path.join(name), "part").unwrap();
    }

    fs::create_dir(path.join("~E5F6A7B.KFS")).unwrap();

    let kept = ["a", "lock", "state.KFS", "sub", "~state.KFS.bak"];
    // The second call has nothing to remove.
    for _ in 0..2 {
        dir.remove_leftovers(&guard).unwrap();
        assert_eq!(names(&path).unwrap(), kept);
    }

    assert_eq!(dir.read_private("a", 1).unwrap(), b"1");
}

#[test]
fn a_leftover_directory_that_holds_something_stays() {
    let (_root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let guard = dir.lock("lock", LockMode::Exclusive).unwrap();
    let full = path.join("~A1B2C3D.KFS");
    fs::create_dir(&full).unwrap();
    // A reserved name in it is not a leftover of this directory.
    fs::write(full.join("~C4D5E6F.KFS"), "part").unwrap();
    fs::write(path.join("~E5F6A7B.KFS"), "part").unwrap();

    dir.remove_leftovers(&guard).unwrap();

    assert_eq!(names(&path).unwrap(), ["lock", "~A1B2C3D.KFS"]);
    assert_eq!(names(&full).unwrap(), ["~C4D5E6F.KFS"]);
}

#[test]
fn a_leftover_link_is_removed_and_its_target_stays() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file;

    #[cfg(windows)]
    use windows_sys::Win32::Foundation::ERROR_PRIVILEGE_NOT_HELD;

    let (root, path) = state().unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let guard = dir.lock("lock", LockMode::Exclusive).unwrap();
    let outside = root.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let kept = outside.join("~A1B2C3D.KFS");
    fs::write(&kept, "kept").unwrap();

    let (dir_link, file_link) = (path.join("~C4D5E6F.KFS"), path.join("~E5F6A7B.KFS"));
    #[cfg(unix)]
    {
        symlink(&outside, &dir_link).unwrap();
        symlink(&kept, &file_link).unwrap();
    }

    #[cfg(windows)]
    {
        junction(&dir_link, &outside);
        match symlink_file(&kept, &file_link) {
            Err(error) if error.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD as i32) => {
                eprintln!("skipping the file link without Windows symlink privileges");
            },
            result => result.unwrap(),
        }
    }

    dir.remove_leftovers(&guard).unwrap();

    assert_eq!(names(&path).unwrap(), ["lock"]);
    assert_eq!(fs::read(&kept).unwrap(), b"kept");
}
