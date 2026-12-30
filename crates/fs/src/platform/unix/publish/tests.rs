use std::{fs, os::unix::fs::MetadataExt};

use tempfile::TempDir;

use super::*;
use crate::refusal;

#[test]
fn a_rename_without_replacing_that_is_not_supported_is_told_apart() {
    // File systems and kernels without this rename return these errors.
    // Nothing falls back to a plain rename.
    for errno in [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP] {
        let error = rename_new_failure(errno);
        assert_eq!(error.kind(), ErrorKind::Unsupported, "{errno:?}");
        assert_eq!(refusal(&error), Some(Refusal::FileSystem), "{errno:?}");
    }

    for (errno, kind) in [
        (Errno::EXIST, ErrorKind::AlreadyExists),
        (Errno::NOENT, ErrorKind::NotFound),
    ] {
        let error = rename_new_failure(errno);
        assert_eq!(error.kind(), kind);
        assert_eq!(error.raw_os_error(), Some(errno.raw_os_error()));
    }
}

#[test]
fn a_new_name_is_given_by_a_rename() {
    let (dir, directory) = staged_data().unwrap();

    let linked = directory
        .install_new(OsStr::new("from"), OsStr::new("to"))
        .unwrap();
    assert!(!linked);
    assert!(!dir.path().join("from").exists());
    assert_eq!(fs::metadata(dir.path().join("to")).unwrap().nlink(), 1);
}

#[test]
fn only_an_unsupported_rename_makes_a_hard_link() {
    let [from, to] = ["from", "to"].map(OsStr::new);

    // File systems and kernels without this rename return these errors.
    for errno in [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP] {
        let (dir, directory) = staged_data().unwrap();
        let linked = directory
            .install_new_by(from, to, |_, _, _| Err(rename_new_failure(errno)))
            .unwrap();
        // The caller removes the temporary name.
        assert!(linked, "{errno:?}");
        assert_eq!(
            fs::metadata(dir.path().join(to)).unwrap().nlink(),
            2,
            "{errno:?}"
        );
    }

    for errno in [
        Errno::PERM,
        Errno::ACCESS,
        Errno::XDEV,
        Errno::EXIST,
        Errno::NOENT,
        Errno::ROFS,
        Errno::NOSPC,
        Errno::IO,
    ] {
        let (dir, directory) = staged_data().unwrap();
        let error = directory
            .install_new_by(from, to, |_, _, _| Err(rename_new_failure(errno)))
            .unwrap_err();
        assert_eq!(error.raw_os_error(), Some(errno.raw_os_error()));
        assert!(!dir.path().join(to).exists(), "{errno:?}");
    }
}

#[test]
fn a_hard_link_does_not_replace_a_taken_name() {
    let (dir, directory) = staged_data().unwrap();
    fs::write(dir.path().join("to"), b"old").unwrap();

    let error = directory
        .install_new_by(OsStr::new("from"), OsStr::new("to"), |_, _, _| {
            Err(rename_new_failure(Errno::NOTSUP))
        })
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert_eq!(fs::read(dir.path().join("to")).unwrap(), b"old");
}

// Creates a temporary directory with a file named `from` to rename.
// Dropping the `TempDir` removes the directory.
fn staged_data() -> io::Result<(TempDir, Directory)> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("from"), b"data")?;
    let directory = Directory::open(dir.path())?;

    Ok((dir, directory))
}
