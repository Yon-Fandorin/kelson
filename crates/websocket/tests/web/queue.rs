//! Tests how incoming messages wait for the reader.

use kelson_websocket::{Connector, WebSocket, WebSocketError};
use wasm_bindgen_test::wasm_bindgen_test;

use super::support::{MIB, assert_closed, connect, connect_with, within};

#[wasm_bindgen_test]
async fn queued_messages_counts_down_as_the_receiver_reads() {
    let socket = flooded(
        Connector::default(),
        "countdown",
        "count=17&bytes=100&close=1",
    )
    .await;
    let (sender, mut receiver) = socket.split();
    assert_eq!(sender.queued_messages(), 17);
    for remaining in (0..17).rev() {
        let text = within(receiver.recv_text()).await.unwrap().unwrap();
        assert_eq!(text.len(), 100);
        assert_eq!(sender.queued_messages(), remaining);
    }

    assert_eq!(within(receiver.recv_text()).await.unwrap(), None);
    assert_eq!(receiver.peer_close_code(), None);
}

#[wasm_bindgen_test]
async fn a_full_queue_ends_the_connection_and_leaves_what_arrived_readable() {
    let mut socket = flooded(Connector::default(), "full", "count=1025&bytes=100").await;
    assert!(matches!(
        socket.send_text("late").await,
        Err(WebSocketError::Closed)
    ));
    assert_eq!(received_until_end(&mut socket).await, (1024, "overflow"));
    assert_eq!(socket.peer_close_code(), None);
    assert!(matches!(
        socket.recv_text().await,
        Err(WebSocketError::Closed)
    ));
}

#[wasm_bindgen_test]
async fn waiting_messages_are_bounded_by_bytes() {
    let query = format!("count=17&bytes={}", 4 * MIB);
    let mut socket = flooded(Connector::default(), "bytes", &query).await;
    assert_eq!(received_until_end(&mut socket).await, (16, "overflow"));
}

#[wasm_bindgen_test]
async fn a_larger_message_limit_holds_larger_messages() {
    let connector = Connector::default().max_message_size(8 * MIB);
    let query = format!("count=2&bytes={}&close=1", 5 * MIB);
    let mut socket = flooded(connector, "larger", &query).await;
    assert_eq!(received_until_end(&mut socket).await, (2, "closed"));
}

#[wasm_bindgen_test]
async fn a_waiting_receiver_drains_a_burst_larger_than_the_queue() {
    let mut socket = connect("/flood?count=1050&bytes=100&close=1").await;
    assert_eq!(received_until_end(&mut socket).await, (1050, "closed"));
}

// The peer sees a close reply or a local overflow before the test starts to read.
async fn flooded(connector: Connector, tag: &str, query: &str) -> WebSocket {
    let socket = connect_with(connector, &format!("/flood/{tag}?{query}")).await;
    assert_closed(tag).await;

    socket
}

async fn received_until_end(socket: &mut WebSocket) -> (usize, &'static str) {
    let mut received = 0;
    loop {
        match within(socket.recv_text()).await {
            Ok(Some(_)) => received += 1,
            Ok(None) => return (received, "closed"),
            Err(WebSocketError::Overflow) => return (received, "overflow"),
            Err(error) => panic!("{error:?}"),
        }
    }
}
