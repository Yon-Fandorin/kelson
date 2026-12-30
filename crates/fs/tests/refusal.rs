//! The reason of a refusal and the errors it is found in.

#[cfg(unix)]
use std::os::unix::fs::symlink;
#[cfg(windows)]
use std::process::Command;
use std::{
    error::Error,
    fmt, fs,
    io::{self, ErrorKind},
    sync::Arc,
};

use kelson_fs::{
    FileLock, LockMode, PrivateDir, Refusal, create_private, create_private_dir,
    open_private_append, private_metadata, read_private, refusal, write_private,
};
use tempfile::tempdir;

#[test]
fn a_refusal_says_why_and_has_no_code_of_the_system() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    write_private(&path, b"data").unwrap();
    fs::hard_link(&path, dir.path().join("second")).unwrap();

    for (result, reason) in [
        (
            read_private(dir.path().join("~a.kfs"), 4).map(drop),
            Refusal::InvalidName,
        ),
        (
            read_private(dir.path().join(".."), 4).map(drop),
            Refusal::InvalidName,
        ),
        (private_metadata(&path).map(drop), Refusal::HardLinks),
    ] {
        let error = result.unwrap_err();
        assert_eq!(refusal(&error), Some(reason), "{error}");
        assert_eq!(error.kind(), ErrorKind::InvalidInput, "{error}");
        assert_eq!(error.raw_os_error(), None, "{error}");
    }
}

#[test]
fn a_file_over_the_limit_of_a_read_is_refused_for_its_size() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    write_private(&path, b"data").unwrap();

    let error = read_private(&path, 3).unwrap_err();
    assert_eq!(refusal(&error), Some(Refusal::SizeLimit), "{error}");
    assert_eq!(error.kind(), ErrorKind::FileTooLarge);
    assert_eq!(error.raw_os_error(), None);
}

#[cfg(unix)]
#[test]
fn an_entry_that_is_not_a_regular_file_is_refused_for_its_type() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("directory");
    fs::create_dir(&path).unwrap();

    for error in [
        read_private(&path, 4).unwrap_err(),
        FileLock::acquire(&path, LockMode::Shared).unwrap_err(),
    ] {
        assert_eq!(refusal(&error), Some(Refusal::FileType), "{error}");
    }
}

// The system refuses these itself: every open of a directory on Windows, and on Unix those that
// would write to it.
#[test]
fn a_directory_that_the_system_refuses_to_open_has_no_reason() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("directory");
    fs::create_dir(&path).unwrap();
    let mut errors = vec![
        open_private_append(&path).unwrap_err(),
        FileLock::acquire(&path, LockMode::Exclusive).unwrap_err(),
    ];
    let kind = if cfg!(windows) {
        errors.push(read_private(&path, 4).unwrap_err());
        errors.push(FileLock::acquire(&path, LockMode::Shared).unwrap_err());

        ErrorKind::PermissionDenied
    } else {
        ErrorKind::IsADirectory
    };

    for error in errors {
        assert_eq!(refusal(&error), None, "{error}");
        assert_eq!(error.kind(), kind, "{error}");
        assert!(error.raw_os_error().is_some(), "{error}");
    }
}

#[cfg(windows)]
#[test]
fn windows_paths_that_cannot_be_used_are_refused_with_their_reason() {
    let root = tempdir().unwrap();
    let target = root.path().join("target");
    fs::create_dir(&target).unwrap();
    let junction = root.path().join("junction");
    let made = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(&target)
        .status();
    assert!(made.is_ok_and(|status| status.success()), "mklink failed");

    for (path, reason) in [
        (r"\\server\share\state".into(), Refusal::NotLocalDisk),
        (root.path().join("state."), Refusal::InvalidName),
        (junction.join("state"), Refusal::ReparsePoint),
    ] {
        let error = read_private(&path, 4).unwrap_err();
        assert_eq!(refusal(&error), Some(reason), "{path:?}: {error}");
    }

    // Only a `PrivateDir` refuses the name of a device by its name.
    let path = root.path().join("state");
    create_private_dir(&path).unwrap();
    let dir = PrivateDir::open(&path).unwrap();
    let error = dir.read_private("NUL", 4).unwrap_err();
    assert_eq!(refusal(&error), Some(Refusal::InvalidName), "{error}");
}

#[test]
fn a_path_given_where_a_name_is_expected_is_refused_as_a_name() {
    let root = tempdir().unwrap();
    let path = root.path().join("state");
    create_private_dir(&path).unwrap();
    let dir = PrivateDir::open(&path).unwrap();

    let error = dir.read_private("a/b", 4).unwrap_err();
    assert_eq!(refusal(&error), Some(Refusal::InvalidName), "{error}");
    assert_eq!(error.kind(), ErrorKind::InvalidInput, "{error}");
}

#[test]
fn an_error_without_a_reason_gives_none() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    write_private(&path, b"data").unwrap();

    for error in [
        read_private(dir.path().join("missing"), 4).unwrap_err(),
        // The system refuses a write beyond the size it allows: EFBIG, or ERROR_FILE_TOO_LARGE.
        io::Error::from_raw_os_error(if cfg!(windows) { 223 } else { 27 }),
        io::Error::other("cause"),
        ErrorKind::PermissionDenied.into(),
    ] {
        assert_eq!(refusal(&error), None, "{error}");
    }

    assert_eq!(refusal(&create_private(&path, b"new").unwrap_err()), None);
}

// The system refuses the link itself, so the error is its own and keeps its code.
#[cfg(unix)]
#[test]
fn a_link_that_the_system_refuses_has_its_code_and_no_reason() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("link");
    symlink("elsewhere", &path).unwrap();

    let error = read_private(&path, 4).unwrap_err();
    assert_eq!(refusal(&error), None, "{error}");
    assert!(error.raw_os_error().is_some(), "{error}");
}

#[test]
fn the_reason_is_found_in_the_errors_that_hold_it() {
    let dir = tempdir().unwrap();
    let reserved = dir.path().join("~a.kfs");
    let reason = Some(Refusal::InvalidName);

    let locking = || {
        FileLock::try_acquire(&reserved, LockMode::Shared)
            .map(drop)
            .unwrap_err()
    };

    assert_eq!(refusal(&locking()), reason);

    let writing = write_private(&reserved, b"data").unwrap_err();
    assert_eq!(refusal(&writing), reason);

    let wrapped = io::Error::other(writing);
    assert_eq!(refusal(&wrapped), reason);
    assert_eq!(refusal(&io::Error::other(wrapped)), reason);

    // An application can keep the error as it is, in a box or in an `Arc`.
    let reading = || read_private(&reserved, 4).unwrap_err();
    let shared: Arc<dyn Error + Send + Sync> = Arc::new(reading());
    let kept: [Box<dyn Error>; 9] = [
        Box::new(Own(reading())),
        Box::new(Own(Box::new(reading()))),
        Box::new(Own(Arc::new(reading()))),
        Box::new(Own(locking())),
        Box::new(Own(Box::new(locking()))),
        Box::new(Own(Arc::new(locking()))),
        Box::new(io::Error::other(Arc::new(reading()))),
        Box::new(Own(shared.clone())),
        Box::new(io::Error::other(shared)),
    ];
    for error in &kept {
        assert_eq!(refusal(&**error), reason, "{error:?}");
    }
}

#[test]
fn the_reason_survives_each_set_of_bounds_on_a_shared_error() {
    let error = read_private("~a.kfs", 0).unwrap_err();
    let shared: Arc<dyn Error + Send + Sync> = Arc::new(error);
    let plain: Arc<dyn Error> = shared.clone();
    let send: Arc<dyn Error + Send> = shared.clone();
    let sync: Arc<dyn Error + Sync> = shared.clone();

    let errors: [&dyn Error; 4] = [&plain, &send, &sync, &shared];
    assert_eq!(errors.map(refusal), [Some(Refusal::InvalidName); 4]);
}

// An error of an application, which keeps another error as its source.
#[derive(Debug)]
struct Own<E>(E);

impl<E> fmt::Display for Own<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("could not load the settings")
    }
}

impl<E: Error + 'static> Error for Own<E> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.0)
    }
}
