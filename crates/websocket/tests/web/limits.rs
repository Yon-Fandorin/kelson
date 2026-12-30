//! Tests browser message limits in both directions.

use kelson_websocket::{Connector, WebSocketError};
use wasm_bindgen_test::wasm_bindgen_test;

use super::support::{MIB, connect, connect_with, within};

#[wasm_bindgen_test]
async fn binary_consumes_one_slot_and_an_oversized_blob_ends_input() {
    let (mut sender, mut receiver) = connect_with(Connector::default().max_message_size(6), "/raw")
        .await
        .split();
    for command in ["binary", "6", "large"] {
        sender.send_text(command).await.unwrap();
    }
    assert!(matches!(
        within(receiver.recv_text()).await,
        Err(WebSocketError::Binary)
    ));
    assert_eq!(
        within(receiver.recv_text()).await.unwrap().as_deref(),
        Some("가가")
    );
    assert!(matches!(
        within(receiver.recv_text()).await,
        Err(WebSocketError::MessageTooLarge)
    ));
    assert!(matches!(
        receiver.recv_text().await,
        Err(WebSocketError::Closed)
    ));
    assert_eq!(receiver.peer_close_code(), None);
}

#[wasm_bindgen_test]
async fn the_message_limit_counts_utf8_bytes() {
    let mut socket = connect_with(Connector::default().max_message_size(200), "/raw").await;
    socket.send_text("200").await.unwrap();
    assert_eq!(
        within(socket.recv_text()).await.unwrap().unwrap().len(),
        200
    );
    socket.send_text("201").await.unwrap();
    assert!(matches!(
        within(socket.recv_text()).await,
        Err(WebSocketError::MessageTooLarge)
    ));
}

#[wasm_bindgen_test]
async fn the_default_limit_rejects_one_byte_over_four_mib() {
    let mut socket = connect("/raw").await;
    socket.send_text((4 * MIB + 1).to_string()).await.unwrap();
    assert!(matches!(
        within(socket.recv_text()).await,
        Err(WebSocketError::MessageTooLarge)
    ));
}

#[wasm_bindgen_test]
async fn an_outgoing_message_over_the_limit_leaves_the_connection_open() {
    let mut socket = connect_with(Connector::default().max_message_size(0), "/echo").await;
    assert!(matches!(
        socket.send_text("a").await,
        Err(WebSocketError::SendTooLarge)
    ));
    socket.send_text("").await.unwrap();
    assert_eq!(
        within(socket.recv_text()).await.unwrap().as_deref(),
        Some("")
    );
}
