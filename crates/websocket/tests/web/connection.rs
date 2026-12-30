//! Tests how browser connections open and end.

use std::{io, time::Duration};

use kelson_websocket::WebSocketError;
use wasm_bindgen_test::wasm_bindgen_test;

use super::support::{assert_closed, connect, sleep, url, wait, within};

#[wasm_bindgen_test]
async fn a_refused_upgrade_fails_to_connect() {
    let error = within(kelson_websocket::connect(&url("/refuse/upgrade")))
        .await
        .unwrap_err();
    assert!(
        matches!(&error, WebSocketError::Connect(cause) if cause.kind() == io::ErrorKind::ConnectionAborted)
    );
    assert!(error.is_transient());
    assert_eq!(error.upgrade_status(), None);
    // A dropped TCP connection would give the browser the same error.
    assert_closed("upgrade").await;
}

#[wasm_bindgen_test]
async fn a_url_that_the_browser_refuses_fails_to_connect() {
    for url in ["ws://[", "ftp://127.0.0.1/secret"] {
        let error = within(kelson_websocket::connect(url)).await.unwrap_err();
        assert!(
            matches!(&error, WebSocketError::Connect(cause) if cause.kind() == io::ErrorKind::InvalidInput),
            "{url}"
        );
        assert!(!error.is_transient(), "{url}");
        assert!(!format!("{error:?}").contains("secret"));
    }
}

#[wasm_bindgen_test]
async fn a_connection_attempt_that_is_dropped_closes_the_socket() {
    let stall = url("/stall/stall");
    let attempt = kelson_websocket::connect(&stall);
    assert!(wait(Duration::from_millis(300), attempt).await.is_none());

    assert_closed("stall").await;
}

#[wasm_bindgen_test]
async fn a_peer_that_closes_ends_the_connection() {
    let mut client = connect("/echo").await;
    client.send_text("close").await.unwrap();
    assert_eq!(within(client.recv_text()).await.unwrap(), None);
    assert_eq!(client.peer_close_code(), Some(1008));
    assert!(matches!(
        client.recv_text().await,
        Err(WebSocketError::Closed)
    ));
    assert!(matches!(
        client.send_text("late").await,
        Err(WebSocketError::Closed)
    ));
    assert!(matches!(
        client.close_with(1000, "done").await,
        Err(WebSocketError::Closed)
    ));
}

#[wasm_bindgen_test]
async fn a_connection_that_breaks_off_is_told_apart() {
    let mut client = connect("/echo").await;
    client.send_text("drop").await.unwrap();
    let error = within(client.recv_text()).await.unwrap_err();
    assert!(
        matches!(&error, WebSocketError::Io(cause) if cause.kind() == io::ErrorKind::ConnectionAborted)
    );
    assert!(error.is_transient());
    assert_eq!(client.peer_close_code(), None);
}

#[wasm_bindgen_test]
async fn a_send_during_the_closing_handshake_fails() {
    let mut socket = connect("/closing").await;
    let error = within(async {
        loop {
            if let Err(error) = socket.send_text("late").await {
                break error;
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(matches!(error, WebSocketError::Closed));
    assert!(matches!(
        socket.send_text("again").await,
        Err(WebSocketError::Closed)
    ));
}
