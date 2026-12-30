//! Bounded reads without private file checks.

use std::{
    fs::{self, File},
    io::{ErrorKind, Seek, SeekFrom},
};

use kelson_fs::{Refusal, read_file, read_file_if_exists, read_open_file, refusal};
use tempfile::tempdir;

#[test]
fn a_read_returns_all_bytes_or_a_size_error() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("input");
    fs::write(&path, b"\0\xff").unwrap();

    assert_eq!(read_file(&path, 2).unwrap(), b"\0\xff");
    assert_eq!(read_file(&path, u64::MAX).unwrap(), b"\0\xff");
    let error = read_file_if_exists(&path, 1).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::FileTooLarge);
    assert_eq!(refusal(&error), Some(Refusal::SizeLimit));
}

#[test]
fn an_open_file_limits_only_the_bytes_left_at_the_current_position() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("input");
    fs::write(&path, b"header:data").unwrap();
    let mut file = File::open(&path).unwrap();
    file.seek(SeekFrom::Start(7)).unwrap();

    let error = read_open_file(&file, 3).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::FileTooLarge);
    assert_eq!(refusal(&error), Some(Refusal::SizeLimit));

    file.seek(SeekFrom::Start(7)).unwrap();
    assert_eq!(read_open_file(&file, 4).unwrap(), b"data");
    assert_eq!(file.stream_position().unwrap(), 11);
    assert!(read_open_file(&file, 0).unwrap().is_empty());
}

#[test]
fn only_a_missing_file_gives_none() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("input");
    assert_eq!(read_file(&path, 0).unwrap_err().kind(), ErrorKind::NotFound);
    assert_eq!(read_file_if_exists(&path, 0).unwrap(), None);
    assert_eq!(read_file_if_exists(path.join("child"), 0).unwrap(), None);

    fs::write(&path, []).unwrap();
    assert_eq!(read_file_if_exists(&path, 0).unwrap(), Some(Vec::new()));
}

#[test]
fn a_file_with_a_reserved_name_can_be_read() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("~input.kfs");
    fs::write(&path, b"abc").unwrap();

    assert_eq!(read_file(&path, 3).unwrap(), b"abc");
    assert_eq!(read_file_if_exists(&path, 3).unwrap().unwrap(), b"abc");
}

#[cfg(unix)]
#[test]
fn links_to_shared_files_are_followed() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = tempdir().unwrap();
    let path = dir.path().join("settings");
    let link = dir.path().join("current");
    symlink(&path, &link).unwrap();
    assert_eq!(read_file_if_exists(&link, 3).unwrap(), None);

    fs::write(&path, b"abc").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    fs::hard_link(&path, dir.path().join("alias")).unwrap();
    assert_eq!(read_file(link, 64).unwrap(), b"abc");
}

#[test]
fn directories_and_devices_are_refused_before_reading() {
    let dir = tempdir().unwrap();
    #[cfg(unix)]
    let device = "/dev/null";
    #[cfg(windows)]
    let device = r"\\.\NUL";

    for path in [dir.path(), device.as_ref()] {
        let error = read_file_if_exists(path, 0).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput, "{path:?}");
        assert_eq!(refusal(&error), Some(Refusal::FileType), "{path:?}");
    }

    let file = File::open(device).unwrap();
    let error = read_open_file(&file, 1).unwrap_err();
    assert_eq!(refusal(&error), Some(Refusal::FileType));
}

#[cfg(unix)]
#[test]
fn a_fifo_needs_no_writer_for_the_read_to_fail() {
    use std::{process::Command, sync::mpsc, thread, time::Duration};

    let dir = tempdir().unwrap();
    let path = dir.path().join("pipe");
    let status = Command::new("mkfifo").arg(&path).status().unwrap();
    assert!(status.success());

    let (send, receive) = mpsc::channel();
    let reader = thread::spawn(move || send.send(read_file(path, 1)).unwrap());
    let result = receive
        .recv_timeout(Duration::from_secs(10))
        .expect("opening the FIFO waited for a writer");
    reader.join().unwrap();

    assert_eq!(refusal(&result.unwrap_err()), Some(Refusal::FileType));
}
