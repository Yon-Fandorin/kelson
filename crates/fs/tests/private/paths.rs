#[cfg(unix)]
use std::os::unix::fs::symlink;
#[cfg(windows)]
use std::os::windows::fs::{symlink_dir, symlink_file};
use std::{
    fs,
    io::{self, ErrorKind},
    path::Path,
};

use kelson_fs::{
    FileLock, LockMode, WriteError, check_private_dir, create_private, create_private_dir,
    private_metadata, private_sidecar_metadata, read_private, replace_existing, write_file,
    write_private,
};
use tempfile::tempdir;
#[cfg(windows)]
use windows_sys::Win32::Foundation::ERROR_PRIVILEGE_NOT_HELD;

use super::support::private_dir;

#[test]
fn links_at_the_filename_or_parent_leave_the_target_untouched() {
    // A private parent lets the sidecar check reach the link.
    let (_root, dir) = private_dir().unwrap();
    let parent = dir.join("parent");
    fs::create_dir(&parent).unwrap();
    let target = parent.join("state");
    let link = dir.join("link");
    let alias = dir.join("alias");
    write_private(&target, b"old").unwrap();
    #[cfg(unix)]
    {
        symlink(&target, &link).unwrap();
        symlink(&parent, &alias).unwrap();
    }

    #[cfg(windows)]
    {
        if let Err(error) = symlink_dir(&parent, &alias) {
            if error.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD as i32) {
                eprintln!("skipping reparse point checks without Windows symlink privileges");
                return;
            }

            panic!("could not create a directory symlink: {error}");
        }

        symlink_file(&target, &link).unwrap();
    }

    assert_invalid_target(&link);
    assert_invalid_target(&alias.join("state"));
    assert_invalid_target(&alias.join("missing"));
    assert!(link.is_symlink());
    assert_eq!(fs::read(&target).unwrap(), b"old");
    assert!(!parent.join("missing").exists());
}

#[test]
fn private_directory_checks_reject_symlinks_with_or_without_suffixes() {
    let root = tempdir().unwrap();
    let dir = root.path().join("data");
    create_private_dir(&dir).unwrap();
    check_private_dir(&dir).unwrap();

    let link = root.path().join("link");
    #[cfg(unix)]
    symlink(&dir, &link).unwrap();
    #[cfg(windows)]
    if let Err(error) = symlink_dir(&dir, &link) {
        if error.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD as i32) {
            eprintln!(
                "skipping private directory symlink checks without Windows symlink privileges"
            );
            return;
        }

        panic!("could not create a directory symlink: {error}");
    }

    assert!(check_private_dir(&link).is_err());
    #[cfg(unix)]
    let suffixes = ["/", "/."];
    #[cfg(windows)]
    let suffixes = ["\\", "\\."];
    for suffix in suffixes {
        let mut raw_link = link.as_os_str().to_owned();
        raw_link.push(suffix);
        assert!(check_private_dir(&raw_link).is_err(), "{raw_link:?}");

        #[cfg(unix)]
        {
            let mut raw_dir = dir.as_os_str().to_owned();
            raw_dir.push(suffix);
            check_private_dir(&raw_dir).unwrap();
        }
    }
}

#[test]
fn directory_and_trailing_separator_are_invalid_file_targets() {
    // A private parent lets the sidecar check reach the target.
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    write_private(&path, b"old").unwrap();
    let sub = dir.join("sub");
    fs::create_dir(&sub).unwrap();

    assert_invalid_target(&sub);
    // Windows fails to open a directory as a file, with another error kind.
    #[cfg(unix)]
    for error in [
        private_metadata(&sub).unwrap_err(),
        private_sidecar_metadata(&sub).unwrap_err(),
        read_private(&sub, 64).unwrap_err(),
    ] {
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
    }

    // Appending raw text avoids normalizing away a trailing dot on verbatim paths.
    #[cfg(windows)]
    let suffixes = ["/", "/.", "\\", "\\."];
    #[cfg(unix)]
    let suffixes = ["/", "/."];
    for suffix in suffixes {
        let mut raw = path.as_os_str().to_owned();
        raw.push(suffix);
        assert_invalid_file_name(Path::new(&raw));
    }

    assert_eq!(fs::read(&path).unwrap(), b"old");
}

#[cfg(windows)]
#[test]
fn network_paths_and_trailing_dots_or_spaces_are_rejected() {
    // The path prefix is refused before anything reaches the network.
    assert_eq!(
        private_metadata(r"\\server\share\state")
            .unwrap_err()
            .kind(),
        ErrorKind::Unsupported
    );

    let dir = tempdir().unwrap();
    for name in ["state.", "state "] {
        assert_invalid_file_name(&dir.path().join(name));
    }

    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn fifo_without_a_writer_is_rejected_without_waiting() {
    use std::{
        sync::mpsc::{self, RecvTimeoutError},
        thread,
        time::Duration,
    };

    use rustix::fs::{CWD, Mode, mkfifoat};

    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("pipe");
    mkfifoat(CWD, &path, Mode::RUSR | Mode::WUSR).unwrap();

    let (done, result) = mpsc::channel();
    let worker = thread::spawn(move || {
        assert_invalid_target(&path);
        done.send(()).unwrap();
    });

    // A failed assertion in the worker closes the channel, and joining reports it.
    assert_ne!(
        result.recv_timeout(Duration::from_secs(10)),
        Err(RecvTimeoutError::Timeout),
        "FIFO operations must finish without a writer"
    );
    worker.join().unwrap();
}

#[cfg(windows)]
#[test]
fn a_verbatim_file_name_cannot_redirect_operations_to_the_parent() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    write_private(&path, b"old").unwrap();
    let sub = dir.path().join("sub");
    fs::create_dir(&sub).unwrap();
    let mut valid = dir.path().as_os_str().to_owned();
    if !valid.to_string_lossy().starts_with(r"\\?\") {
        valid.push("/state");
        assert_eq!(read_private(&valid, 3).unwrap(), b"old");
    }

    let mut raw = sub.canonicalize().unwrap().into_os_string();
    assert!(raw.to_string_lossy().starts_with(r"\\?\"));
    raw.push(r"\../state");
    let invalid = Path::new(&raw);

    assert_eq!(
        read_private(invalid, 64).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    for result in write_attempts(invalid) {
        assert!(
            matches!(&result, Err(WriteError::BeforePublish(e)) if e.kind() == ErrorKind::InvalidInput),
            "{result:?}"
        );
    }

    assert_eq!(
        io::Error::from(FileLock::try_acquire(invalid, LockMode::Shared).unwrap_err()).kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        FileLock::acquire_existing(invalid, LockMode::Shared)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(fs::read(&path).unwrap(), b"old");
    assert_eq!(fs::read_dir(&sub).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn alternate_data_streams_are_rejected() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    write_private(&path, b"old").unwrap();
    assert_invalid_file_name(&dir.path().join("state:stream"));
    assert_eq!(read_private(&path, 3).unwrap(), b"old");
}

#[track_caller]
fn assert_invalid_target(path: &Path) {
    for result in open_attempts(path) {
        assert!(result.is_err(), "{path:?}: {result:?}");
    }

    // The error kind differs between links, directories, and platforms, but no write publishes.
    for result in write_attempts(path) {
        assert!(
            matches!(
                result,
                Err(WriteError::BeforePublish(_) | WriteError::AlreadyExists(_))
            ),
            "{path:?}: {result:?}"
        );
    }
}

// Checks a path that every call refuses by its text, before it opens anything.
#[track_caller]
fn assert_invalid_file_name(path: &Path) {
    for result in open_attempts(path) {
        assert!(
            matches!(&result, Err(e) if e.kind() == ErrorKind::InvalidInput),
            "{path:?}: {result:?}"
        );
    }

    for result in write_attempts(path) {
        assert!(
            matches!(&result, Err(WriteError::BeforePublish(e)) if e.kind() == ErrorKind::InvalidInput),
            "{path:?}: {result:?}"
        );
    }
}

fn open_attempts(path: &Path) -> [io::Result<()>; 5] {
    [
        private_metadata(path).map(drop),
        private_sidecar_metadata(path).map(drop),
        read_private(path, 64).map(drop),
        FileLock::try_acquire(path, LockMode::Exclusive)
            .map(drop)
            .map_err(io::Error::from),
        FileLock::acquire_existing(path, LockMode::Shared).map(drop),
    ]
}

fn write_attempts(path: &Path) -> [Result<(), WriteError>; 4] {
    [
        write_private(path, b"new"),
        create_private(path, b"new"),
        write_file(path, b"new"),
        replace_existing(path, b"new"),
    ]
}
