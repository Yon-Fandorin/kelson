//! Tests messages that arrive before the browser driver can read them.

use std::{num::NonZeroUsize, time::Duration};

use kelson_jsonrpc::{Connection, ConnectionError, Incoming, websocket};
use serde_json::Value;
use wasm_bindgen_test::wasm_bindgen_test;

use super::support::{Note, assert_closed, sleep, url, within};

// The driver reads one message before its first write and the other after it.
#[wasm_bindgen_test]
async fn messages_waiting_for_the_driver_stay_with_recv() {
    let socket = within(websocket::connect(&url("/flood?count=2&bytes=100")))
        .await
        .unwrap();
    sleep(Duration::from_secs(1)).await;
    let client = Connection::from_websocket(socket).unwrap();
    let mut stream = within(client.call_stream("stream", ())).await.unwrap();

    for _ in 0..2 {
        tokio::select! {
            message = within(client.recv()) => assert!(matches!(message.unwrap(), Incoming::Notification { .. })),
            message = stream.recv() => panic!("the queued call took {message:?}"),
        }
    }
}

#[wasm_bindgen_test]
async fn a_full_queue_ends_the_connection_and_keeps_that_reason() {
    let client = flooded("full").await;
    assert_eq!(received_until_error(&client).await, (1024, "overflow"));
    assert_eq!(within(client.on_disconnect()).await.peer_close_code(), None);
    let error = within(client.call::<Value>("echo", ())).await.unwrap_err();
    assert!(matches!(error, ConnectionError::Overflow), "{error:?}");
}

#[wasm_bindgen_test]
async fn a_send_into_an_ending_connection_leaves_what_arrived_readable() {
    let client = flooded("ending").await;
    let (sent, received) =
        tokio::join!(biased; client.notify(&Note::Close), received_until_error(&client));
    assert_eq!(received, (1024, "overflow"));
    assert!(matches!(sent, Err(ConnectionError::Overflow)), "{sent:?}");
}

#[wasm_bindgen_test]
async fn a_waiting_receiver_drains_a_burst_larger_than_the_queue() {
    let builder = Connection::builder().receive_buffer_capacity(NonZeroUsize::MIN);
    let socket = within(websocket::connect(&url(
        "/flood/burst?count=16&bytes=100&close=1",
    )))
    .await
    .unwrap();
    assert_closed("burst").await;
    let client = builder.build_from_websocket(socket).unwrap();

    assert_eq!(received_until_error(&client).await, (16, "closed"));
}

// A browser sees the overflow before the driver starts, even if the close event comes later.
async fn flooded(tag: &str) -> Connection {
    let path = format!("/flood/{tag}?count=1025&bytes=100");
    let socket = within(websocket::connect(&url(&path))).await.unwrap();
    assert_closed(tag).await;

    Connection::from_websocket(socket).unwrap()
}

// Returns how many messages arrive before the connection ends, and why it ends.
async fn received_until_error(client: &Connection) -> (usize, &'static str) {
    let mut received = 0;

    loop {
        match within(client.recv()).await {
            Ok(_) => received += 1,
            Err(ConnectionError::Closed) => return (received, "closed"),
            Err(ConnectionError::Overflow) => return (received, "overflow"),
            Err(error) => panic!("{error:?}"),
        }
    }
}
