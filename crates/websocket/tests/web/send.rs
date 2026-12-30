//! Tests how the sender waits for space in the browser's buffer.

use std::time::Duration;

use wasm_bindgen_test::wasm_bindgen_test;

use super::support::{MIB, connect, wait, within};

#[wasm_bindgen_test]
async fn a_sender_waits_while_the_peer_does_not_read() {
    let (mut sender, mut receiver) = connect("/deaf").await.split();
    let big = "x".repeat(MIB);
    for _ in 0..64 {
        match wait(Duration::from_millis(500), sender.send_text(&big)).await {
            Some(sent) => sent.unwrap(),
            None => {
                let message = within(receiver.recv_text()).await.unwrap();
                assert_eq!(message.as_deref(), Some("still_here"));
                return;
            },
        }
    }
    panic!("no send waited");
}

#[wasm_bindgen_test]
async fn sends_past_the_buffer_reach_a_peer_that_reads() {
    let mut socket = connect("/echo").await;
    let big = "x".repeat(MIB);
    for _ in 0..12 {
        within(socket.send_text(&big)).await.unwrap();
    }

    socket.send_text("count").await.unwrap();
    assert_eq!(
        within(socket.recv_text()).await.unwrap().as_deref(),
        Some("12")
    );
}
