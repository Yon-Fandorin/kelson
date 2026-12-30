//! Covers a bind that cannot read the path of its new socket.

use std::{
    fs, io,
    os::unix::fs::{FileTypeExt, PermissionsExt},
};

use tempfile::{TempDir, tempdir};

use super::{UdsListener, bind_inspecting};

fn private_dir() -> io::Result<TempDir> {
    let dir = tempdir()?;
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;

    Ok(dir)
}

#[tokio::test]
async fn a_bind_that_cannot_read_its_new_path_reports_the_name_it_leaves() {
    let dir = private_dir().unwrap();
    let path = dir.path().join("socket");
    let error = bind_inspecting(&path, || Err(io::ErrorKind::PermissionDenied.into())).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert!(error.to_string().contains("may remain"), "{error}");
    assert!(fs::symlink_metadata(&path).unwrap().file_type().is_socket());
    assert_eq!(
        UdsListener::bind(&path).unwrap_err().kind(),
        io::ErrorKind::AddrInUse
    );
}

#[tokio::test]
async fn a_bind_that_cannot_read_its_new_path_keeps_a_replacement() {
    let dir = private_dir().unwrap();
    let path = dir.path().join("socket");
    let error = bind_inspecting(&path, || {
        fs::remove_file(&path)?;
        fs::write(&path, "replacement")?;

        Err(io::ErrorKind::NotFound.into())
    })
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(error.to_string().contains("may remain"), "{error}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "replacement");
}
