use std::{
    error::Error,
    io::{self, ErrorKind},
};

use kelson_fs::{Refusal, WriteError, create_private, refusal, write_private};
use tempfile::tempdir;

#[test]
fn write_errors_leave_the_cause_to_the_source() {
    let cause = || io::Error::other("cause");
    for (error, message) in [
        (
            WriteError::AlreadyExists(cause()),
            "destination already exists",
        ),
        (WriteError::BeforePublish(cause()), "could not publish file"),
        (
            WriteError::AfterPublish(cause()),
            "file already published but cleanup or directory sync failed",
        ),
    ] {
        assert_eq!(error.to_string(), message);
        assert_eq!(error.source().unwrap().to_string(), "cause");
    }
}

#[test]
fn into_cause_gives_the_io_error_itself() {
    let cause = || io::Error::from_raw_os_error(5);
    for error in [
        WriteError::AlreadyExists(cause()),
        WriteError::BeforePublish(cause()),
        WriteError::AfterPublish(cause()),
    ] {
        let taken = error.into_cause();
        assert_eq!(taken.raw_os_error(), Some(5));
        assert_eq!(taken.to_string(), cause().to_string());
    }

    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    create_private(&path, b"old").unwrap();
    let taken = create_private(&path, b"new").unwrap_err().into_cause();
    assert_eq!(taken.kind(), ErrorKind::AlreadyExists);
    assert!(taken.raw_os_error().is_some(), "{taken}");
}

#[test]
fn a_write_error_becomes_an_io_error_that_keeps_its_kind_and_itself() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state");
    create_private(&path, b"old").unwrap();

    let error = create_private(&path, b"new").unwrap_err();
    let code = error
        .source()
        .and_then(|cause| cause.downcast_ref::<io::Error>())
        .and_then(io::Error::raw_os_error);
    assert!(code.is_some(), "{error:?}");

    let converted = io::Error::from(error);
    assert_eq!(converted.kind(), ErrorKind::AlreadyExists);
    assert_eq!(converted.to_string(), "destination already exists");
    assert_eq!(converted.raw_os_error(), None);
    let held = converted.downcast::<WriteError>().unwrap();
    assert!(
        matches!(&held, WriteError::AlreadyExists(cause) if cause.raw_os_error() == code),
        "{held:?}"
    );

    let refused = io::Error::from(write_private(dir.path().join("~a.kfs"), b"").unwrap_err());
    assert_eq!(refused.kind(), ErrorKind::InvalidInput);
    assert_eq!(refusal(&refused), Some(Refusal::InvalidName));
    // The sentence of the refusal is not in the message but in the source.
    assert_eq!(refused.to_string(), "could not publish file");
    assert_eq!(
        refused.source().map(ToString::to_string).as_deref(),
        Some("file names matching ~*.KFS are reserved for temporary files")
    );
}
