//! Checks Unix socket ownership, byte streams, and cleanup.

#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::{
    env, fs, io,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    pin::pin,
    task::{Context, Waker},
    time::Duration,
};

use kelson_ipc::{UdsListener, connect_uds};
use tempfile::{TempDir, tempdir};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};

const TIMEOUT: Duration = Duration::from_secs(5);

fn private_dir() -> io::Result<TempDir> {
    let dir = tempdir()?;
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;

    Ok(dir)
}

#[tokio::test]
async fn raw_streams_preserve_the_first_byte_across_shutdown_and_rebind() {
    let dir = private_dir().unwrap();
    let path = dir.path().join("socket");
    assert_eq!(
        connect_uds(&path).await.unwrap_err().kind(),
        io::ErrorKind::NotFound
    );

    timeout(TIMEOUT, async {
        for explicit_close in [true, false] {
            let case = format!("explicit close {explicit_close}");
            let listener = UdsListener::bind(&path).unwrap();
            assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600, "{case}");
            assert_eq!(
                UdsListener::bind(&path).unwrap_err().kind(),
                io::ErrorKind::AddrInUse,
                "{case}"
            );

            let mut client = connect_uds(&path).await.unwrap();
            let bytes = [0, 0xff, b'\n', 0];
            client.write_all(&bytes).await.unwrap();
            let mut server = listener.accept().await.unwrap();

            if explicit_close {
                listener.close().unwrap();
            } else {
                drop(listener);
            }

            assert!(!path.try_exists().unwrap(), "{case}");
            let rebound = UdsListener::bind(&path).unwrap();

            client.write_all(b"hello").await.unwrap();
            client.shutdown().await.unwrap();
            let mut received = [0; 4];
            server.read_exact(&mut received).await.unwrap();
            assert_eq!(received, bytes, "{case}");
            let mut request = Vec::new();
            server.read_to_end(&mut request).await.unwrap();
            assert_eq!(request, b"hello", "{case}");

            server.write_all(&received).await.unwrap();
            server.write_all(b"reply").await.unwrap();
            drop(server);
            client.read_exact(&mut received).await.unwrap();
            assert_eq!(received, bytes, "{case}");
            let mut reply = Vec::new();
            client.read_to_end(&mut reply).await.unwrap();
            assert_eq!(reply, b"reply", "{case}");
            drop(client);
            assert!(path.try_exists().unwrap(), "{case}");
            rebound.close().unwrap();
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn cancelling_a_pending_accept_leaves_the_next_connection_available() {
    let dir = private_dir().unwrap();
    let path = dir.path().join("socket");
    let listener = UdsListener::bind(&path).unwrap();
    let mut context = Context::from_waker(Waker::noop());
    assert!(pin!(listener.accept()).poll(&mut context).is_pending());

    timeout(TIMEOUT, async {
        let _client = connect_uds(&path).await.unwrap();
        listener.accept().await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "requires root and a test executable accessible to UID 65534"]
async fn both_ends_reject_a_different_uid_and_the_listener_accepts_again() {
    // The child runs this same test, so keep the name equal to the function name.
    const NAME: &str = "both_ends_reject_a_different_uid_and_the_listener_accepts_again";
    const SOCKET: &str = "KELSON_IPC_UID_TEST_SOCKET";

    if let Some(path) = env::var_os(SOCKET) {
        let error = connect_uds(path).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        // A filesystem denial would carry an OS error code.
        assert_eq!(error.raw_os_error(), None, "{error}");
        return;
    }

    // The child may not be able to traverse the parent's TMPDIR.
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let path = dir.path().join("socket");
    let listener = UdsListener::bind(&path).unwrap();
    // Let the child reach the credential check through the filesystem.
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o711)).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o622)).unwrap();

    timeout(TIMEOUT, async {
        let status = Command::new(env::current_exe().unwrap())
            .args(["--ignored", "--exact", NAME])
            .env(SOCKET, &path)
            .uid(65534)
            .kill_on_drop(true)
            .status()
            .await
            .unwrap();
        assert!(status.success());
        assert_eq!(
            listener.accept().await.unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );

        let _client = connect_uds(&path).await.unwrap();
        listener.accept().await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn bind_rejects_shared_and_symlinked_directories_and_occupied_names() {
    let dir = private_dir().unwrap();
    let path = dir.path().join("socket");
    // Any permission for the group or for others shares the directory.
    for mode in [0o740, 0o720, 0o710, 0o704, 0o702, 0o701] {
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(mode)).unwrap();
        let result = UdsListener::bind(&path);
        assert!(
            matches!(&result, Err(error) if error.kind() == io::ErrorKind::PermissionDenied),
            "mode {mode:o} returned {result:?}"
        );
        assert!(!path.try_exists().unwrap(), "mode {mode:o}");
    }

    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let link = dir.path().join("link");
    symlink(dir.path(), &link).unwrap();
    assert_eq!(
        UdsListener::bind(link.join("socket")).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        UdsListener::bind("relative").unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );

    fs::write(&path, "keep").unwrap();
    assert_eq!(
        UdsListener::bind(&path).unwrap_err().kind(),
        io::ErrorKind::AddrInUse
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "keep");
}

#[test]
fn bind_outside_a_runtime_fails_without_creating_a_socket() {
    let dir = private_dir().unwrap();
    let path = dir.path().join("socket");
    assert_eq!(
        UdsListener::bind(&path).unwrap_err().kind(),
        io::ErrorKind::Other
    );
    assert!(!path.try_exists().unwrap());
}

#[tokio::test]
async fn cleanup_preserves_replacements_and_tolerates_a_missing_name() {
    let dir = private_dir().unwrap();
    let path = dir.path().join("socket");
    let original = UdsListener::bind(&path).unwrap();
    fs::rename(&path, dir.path().join("moved")).unwrap();
    let replacement = UdsListener::bind(&path).unwrap();
    assert_eq!(original.close().unwrap_err().kind(), io::ErrorKind::Other);
    assert!(path.try_exists().unwrap());

    fs::remove_file(&path).unwrap();
    fs::write(&path, "replacement").unwrap();
    drop(replacement);
    assert_eq!(fs::read_to_string(&path).unwrap(), "replacement");

    fs::remove_file(&path).unwrap();
    let listener = UdsListener::bind(&path).unwrap();
    fs::remove_file(&path).unwrap();
    listener.close().unwrap();
}
