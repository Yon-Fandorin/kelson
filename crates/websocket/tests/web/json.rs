//! Tests text and JSON on the same browser connection.

use std::collections::BTreeMap;

use kelson_websocket::WebSocketError;
use wasm_bindgen_test::wasm_bindgen_test;

use super::support::{connect, within};

#[wasm_bindgen_test]
async fn text_and_json_share_the_socket_and_preserve_message_boundaries() {
    let mut socket = connect("/echo").await;
    let raw = " { \"price\": 1.00 }\n";
    socket.send_text(raw).await.unwrap();
    assert_eq!(
        within(socket.recv_text()).await.unwrap().as_deref(),
        Some(raw)
    );
    socket.send_json(&[1, 2]).await.unwrap();
    assert_eq!(
        within(socket.recv_json::<[u8; 2]>()).await.unwrap(),
        Some([1, 2])
    );

    let (mut sender, mut receiver) = socket.split();
    sender.send_text("invalid").await.unwrap();
    sender.send_json("한글").await.unwrap();
    assert!(matches!(
        within(receiver.recv_json::<String>()).await,
        Err(WebSocketError::Decode { .. })
    ));
    assert_eq!(
        within(receiver.recv_json::<String>())
            .await
            .unwrap()
            .as_deref(),
        Some("한글")
    );
}

#[wasm_bindgen_test]
async fn a_json_encoding_error_leaves_the_connection_usable() {
    let mut socket = connect("/echo").await;
    // JSON object keys cannot be tuples.
    let invalid = BTreeMap::from([((1, 2), true)]);
    assert!(matches!(
        socket.send_json(&invalid).await,
        Err(WebSocketError::Encode)
    ));

    socket.send_json(&true).await.unwrap();
    assert_eq!(
        within(socket.recv_json::<bool>()).await.unwrap(),
        Some(true)
    );
}
