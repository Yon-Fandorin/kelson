//! Checks the peer user on both ends of a connected Unix socket.

#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::time::Duration;

use kelson_auth::check_same_user;
use tokio::{
    net::{UnixListener, UnixStream},
    time::timeout,
};

// The timeout keeps the test from hanging during connect or accept.
const TIMEOUT: Duration = Duration::from_secs(5);

#[tokio::test]
async fn both_ends_of_a_local_connection_see_the_same_user() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("peer");
    let listener = UnixListener::bind(&path).unwrap();

    timeout(TIMEOUT, async {
        let client = UnixStream::connect(path).await.unwrap();
        let (server, _) = listener.accept().await.unwrap();

        check_same_user(&client).unwrap();
        check_same_user(&server).unwrap();
    })
    .await
    .unwrap();
}
