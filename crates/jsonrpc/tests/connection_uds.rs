//! Same-user Unix socket connection.

#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::{fs, os::unix::fs::PermissionsExt, time::Duration};

use kelson_jsonrpc::{
    Connection, ConnectionError, Message, NdjsonReader, NdjsonWriter, RawJson,
    ipc::{UdsListener, connect_uds},
};
use serde_json::Value;
use tokio::time::timeout;

#[tokio::test]
async fn calls_a_local_service_and_observes_disconnect() {
    timeout(Duration::from_secs(5), async {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("rpc");
        let listener = UdsListener::bind(&path).unwrap();
        let (read, write) = connect_uds(&path).await.unwrap().into_split();
        let client = Connection::from_io(read, write).unwrap();
        let (read, write) = listener.accept().await.unwrap().into_split();
        let mut reader = NdjsonReader::new(read);
        let mut writer = NdjsonWriter::new(write);
        let respond = async move {
            let Some(Message::Request { id, method, .. }) = reader.recv().await.unwrap() else {
                panic!("expected request")
            };
            writer
                .send(&Message::Success {
                    id,
                    result: RawJson::new(&method).unwrap(),
                })
                .await
                .unwrap();
        };

        let (result, ()) = tokio::join!(client.call::<Value>("ping", ()), respond);
        assert_eq!(result.unwrap(), "ping");
        let received = client.recv().await;
        assert!(
            matches!(received, Err(ConnectionError::Closed)),
            "{received:?}"
        );
        listener.close().unwrap();
    })
    .await
    .unwrap();
}
