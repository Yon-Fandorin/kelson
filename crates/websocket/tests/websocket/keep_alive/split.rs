use std::{io, pin::pin, time::Duration};

use futures_util::{SinkExt, poll};
use kelson_websocket::{
    WebSocketError,
    tungstenite::{Message as Frame, protocol::Role},
};
use tokio::{
    io::AsyncReadExt,
    sync::oneshot,
    task::{
        coop::{consume_budget, has_budget_remaining},
        yield_now,
    },
    time::{advance, timeout},
};

use super::support::{LIMIT, keep_alive_ping};
use crate::{
    gate::{gated_connection, update_gate},
    support::{PIPE_BYTES, assert_next_frames, connect, is_io_error, ping, sample_text},
};

#[tokio::test(start_paused = true)]
async fn incoming_bytes_at_the_deadline_restart_a_blocked_send() {
    let (socket, mut peer) = connect().await.unwrap();
    let (mut tx, mut rx) = socket.keep_alive_timeout(LIMIT).split();
    let (armed, waiting) = oneshot::channel();
    let (resume, received) = oneshot::channel();
    let writer = tokio::spawn(async move {
        let large = "x".repeat(2 * PIPE_BYTES);
        let mut send = pin!(tx.send_text(&large));
        assert!(poll!(&mut send).is_pending());
        advance(LIMIT / 2).await;
        assert!(poll!(&mut send).is_pending());
        armed.send(()).unwrap();
        received.await.unwrap();
        // The deadline is ready, but the other task just read new bytes.
        assert!(poll!(&mut send).is_pending());

        send.await
    });

    waiting.await.unwrap();
    // Move past the timer tick without reaching the one-second grace period.
    advance(LIMIT / 2 + Duration::from_millis(2)).await;
    let note = sample_text("alive");
    peer.send(Frame::text(note.clone())).await.unwrap();
    assert_eq!(rx.recv_text().await.unwrap(), Some(note));
    resume.send(()).unwrap();
    assert!(matches!(
        writer.await.unwrap(),
        Err(WebSocketError::TimedOut)
    ));
    assert!(matches!(rx.recv_text().await, Err(WebSocketError::Closed)));
}

#[tokio::test(start_paused = true)]
async fn the_receiver_takes_the_timer_back_when_a_send_ends() {
    let (socket, mut peer) = connect().await.unwrap();
    let (mut tx, mut rx) = socket.keep_alive_timeout(LIMIT).split();
    let large = "x".repeat(PIPE_BYTES * 3 / 2);
    let mut send = pin!(tx.send_text(&large));
    assert!(poll!(&mut send).is_pending());
    let reader = tokio::spawn(async move { rx.recv_text().await });

    // The receiver spends both wakes, the one of the timer and the one for the room in the pipe,
    // while the timer still belongs to the send.
    advance(LIMIT / 2 + Duration::from_millis(2)).await;
    yield_now().await;
    let mut prefix = [0; PIPE_BYTES];
    peer.get_mut().read_exact(&mut prefix).await.unwrap();
    yield_now().await;
    assert!(poll!(&mut send).is_ready());

    // The peer is silent from here on.
    assert!(matches!(
        timeout(LIMIT * 4, reader).await.unwrap().unwrap(),
        Err(WebSocketError::TimedOut)
    ));
}

#[tokio::test(start_paused = true)]
async fn a_ready_message_wins_over_the_receive_deadline() {
    let (socket, mut peer) = connect().await.unwrap();
    let (mut tx, mut rx) = socket.keep_alive_timeout(LIMIT).split();
    let note = sample_text("alive");
    {
        let mut read = pin!(rx.recv_text());
        assert!(poll!(&mut read).is_pending());
        advance(LIMIT / 2).await;
        assert!(poll!(&mut read).is_pending());
        assert_next_frames(&mut peer, [keep_alive_ping()]).await;
        // Move past the timer tick without reaching the one-second grace period.
        advance(LIMIT / 2 + Duration::from_millis(2)).await;
        peer.send(Frame::text(note.clone())).await.unwrap();
        assert_eq!(read.await.unwrap(), Some(note.clone()));
    }

    assert!(timeout(LIMIT / 3, rx.recv_text()).await.is_err());
    tx.send_text(&note).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_keep_alive_ping_preserves_a_failed_pong_and_the_ready_message() {
    let (socket, mut peer, gate) =
        gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
            .await
            .unwrap();
    let (mut tx, mut rx) = socket.keep_alive_timeout(LIMIT).split();
    gate.borrow_mut().blocked = true;
    peer.send(ping(1)).await.unwrap();
    assert!(timeout(LIMIT * 2 / 3, rx.recv_text()).await.is_err());
    let note = sample_text("arrived");
    peer.send(Frame::text(note.clone())).await.unwrap();
    update_gate(&gate, |gate| {
        gate.blocked = false;
        gate.reset_next_write = true;
    })
    .unwrap();

    while has_budget_remaining() {
        consume_budget().await;
    }

    assert_eq!(rx.recv_text().await.unwrap(), Some(note.clone()));
    assert!(is_io_error(
        &tx.send_text(&note).await.unwrap_err(),
        io::ErrorKind::ConnectionReset
    ));
    assert!(matches!(rx.recv_text().await, Err(WebSocketError::Closed)));
}
