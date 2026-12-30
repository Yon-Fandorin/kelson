use std::{io, pin::pin, time::Duration};

use futures_util::{SinkExt, StreamExt, poll};
use kelson_websocket::{
    WebSocketError,
    tungstenite::{
        Message as Frame,
        protocol::{Role, frame::coding::CloseCode},
    },
};
use tokio::{
    io::AsyncReadExt,
    sync::oneshot,
    task::coop::{consume_budget, has_budget_remaining},
    time::timeout,
};

use super::{
    gate::{FlushGate, gated_connection, release_writes},
    support::{
        MANY_PINGS, PIPE_BYTES, TIMEOUT, assert_next_frames, assert_stream_dropped, close_frame,
        connect, is_io_error, ping, pong, sample_text, send_pings,
    },
};

#[tokio::test(start_paused = true)]
async fn idle_handles_do_not_close_the_other_half() {
    let (socket, mut peer) = connect().await.unwrap();
    let (mut tx, mut rx) = socket.split();
    let note = sample_text("ready");
    drop(tx.send_text(&note));
    tx.send_text(&note).await.unwrap();
    drop(tx);
    peer.send(ping(7)).await.unwrap();
    peer.close(None).await.unwrap();
    assert_eq!(rx.recv_text().await.unwrap(), None);
    assert_next_frames(
        &mut peer,
        [Frame::text(note.clone()), pong(7), Frame::Close(None)],
    )
    .await;
    assert!(matches!(rx.recv_text().await, Err(WebSocketError::Closed)));

    let (socket, mut peer) = connect().await.unwrap();
    let (mut tx, rx) = socket.split();
    drop(rx);
    tx.send_text(&note).await.unwrap();
    assert_next_frames(&mut peer, [Frame::text(note.clone())]).await;
    drop(tx);
    assert_stream_dropped(&mut peer).await;
}

#[tokio::test(start_paused = true)]
async fn a_failed_write_preserves_buffered_messages_without_waiting_for_more() {
    let (socket, mut peer, gate) =
        gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
            .await
            .unwrap();
    let (mut tx, mut rx) = socket.split();
    let first = sample_text("first");
    let last = sample_text("last");
    peer.feed(Frame::text(first.clone())).await.unwrap();
    peer.feed(ping(1)).await.unwrap();
    peer.send(Frame::text(last.clone())).await.unwrap();
    assert_eq!(rx.recv_text().await.unwrap(), Some(first.clone()));

    gate.borrow_mut().reset_next_write = true;
    assert!(is_io_error(
        &tx.send_text(&first).await.unwrap_err(),
        io::ErrorKind::ConnectionReset
    ));
    assert!(matches!(
        tx.send_text(&first).await,
        Err(WebSocketError::Closed)
    ));
    assert!(matches!(tx.close().await, Err(WebSocketError::Closed)));
    assert_eq!(
        timeout(TIMEOUT, rx.recv_text()).await.unwrap().unwrap(),
        Some(last)
    );
    assert!(matches!(
        timeout(TIMEOUT, rx.recv_text()).await.unwrap(),
        Err(WebSocketError::Closed)
    ));
    assert_stream_dropped(&mut peer).await;
}

#[tokio::test(start_paused = true)]
async fn a_peer_cannot_keep_a_failed_writer_alive_by_sending_more_messages() {
    let (socket, mut peer, gate) =
        gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
            .await
            .unwrap();
    let (mut tx, mut rx) = socket.split();
    let note = sample_text("ready");
    peer.send(Frame::text(note.clone())).await.unwrap();
    gate.borrow_mut().reset_next_write = true;
    assert!(is_io_error(
        &tx.send_text(&note).await.unwrap_err(),
        io::ErrorKind::ConnectionReset
    ));

    // A task without budget still gets the message that arrived before the failure.
    while has_budget_remaining() {
        consume_budget().await;
    }

    assert_eq!(rx.recv_text().await.unwrap(), Some(note));

    peer.send(Frame::text(sample_text("late"))).await.unwrap();
    assert!(matches!(rx.recv_text().await, Err(WebSocketError::Closed)));
    assert_stream_dropped(&mut peer).await;
}

#[tokio::test(start_paused = true)]
async fn a_failed_writer_records_the_peer_close_without_repeating_the_write_error() {
    let (socket, mut peer, gate) =
        gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
            .await
            .unwrap();
    let (mut tx, mut rx) = socket.split();
    peer.send(close_frame(CloseCode::Policy, "")).await.unwrap();
    gate.borrow_mut().reset_next_write = true;
    assert!(is_io_error(
        &tx.send_text(sample_text("ready")).await.unwrap_err(),
        io::ErrorKind::ConnectionReset
    ));

    assert!(matches!(rx.recv_text().await, Err(WebSocketError::Closed)));
    assert_eq!(rx.peer_close_code(), Some(1008));
    assert_stream_dropped(&mut peer).await;
}

#[tokio::test(start_paused = true)]
async fn local_close_wakes_the_receiver_before_the_peer_replies() {
    let (socket, mut peer) = connect().await.unwrap();
    let (tx, mut rx) = socket.split();
    let (armed, waiting) = oneshot::channel();
    let reader = tokio::spawn(async move {
        let mut read = pin!(rx.recv_text());
        assert!(poll!(&mut read).is_pending());
        armed.send(()).unwrap();

        read.await
    });

    waiting.await.unwrap();
    let mut close = pin!(tx.close());
    assert!(poll!(&mut close).is_pending());
    assert!(matches!(
        timeout(TIMEOUT, reader).await.unwrap().unwrap(),
        Err(WebSocketError::Closed)
    ));

    peer.send(Frame::text(sample_text("late"))).await.unwrap();
    assert!(poll!(&mut close).is_pending());
    assert_next_frames(&mut peer, [Frame::Close(None)]).await;
    assert!(poll!(&mut close).is_pending());
    peer.flush().await.unwrap();
    close.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_peer_close_in_progress_takes_precedence_over_local_close() {
    let (socket, mut peer, gate) =
        gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
            .await
            .unwrap();
    let (mut tx, mut rx) = socket.split();
    gate.borrow_mut().flush = FlushGate::Blocked;
    peer.close(None).await.unwrap();
    let mut read = pin!(rx.recv_text());
    assert!(poll!(&mut read).is_pending());
    // Abandoning a new send must not cancel the reply that already owns the socket.
    assert!(poll!(pin!(tx.send_text(sample_text("late")))).is_pending());
    assert!(matches!(tx.close().await, Err(WebSocketError::Closed)));
    release_writes(&gate).unwrap();
    assert_eq!(read.await.unwrap(), None);
    assert_next_frames(&mut peer, [Frame::Close(None)]).await;
}

#[tokio::test(start_paused = true)]
async fn a_new_send_finishes_the_close_reply_while_recv_is_parked() {
    let (socket, mut peer, gate) =
        gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
            .await
            .unwrap();
    let (mut tx, mut rx) = socket
        .keep_alive_timeout(Duration::from_millis(300))
        .split();
    gate.borrow_mut().flush = FlushGate::Blocked;
    peer.close(None).await.unwrap();
    let mut read = pin!(rx.recv_text());
    assert!(poll!(&mut read).is_pending());

    let note = sample_text("late");
    let mut send = pin!(tx.send_text(&note));
    assert!(poll!(&mut send).is_pending());
    release_writes(&gate).unwrap();
    assert!(matches!(
        timeout(TIMEOUT, send).await.unwrap(),
        Err(WebSocketError::Closed)
    ));
    assert_next_frames(&mut peer, [Frame::Close(None)]).await;
    assert_eq!(read.await.unwrap(), None);
}

#[tokio::test(start_paused = true)]
async fn cancelling_either_a_partial_send_or_its_close_reply_wakes_the_other_task() {
    for cancel_send in [false, true] {
        let (socket, mut peer) = connect().await.unwrap();
        let (mut tx, mut rx) = socket.split();
        let (written, partial) = oneshot::channel();
        let (closing, reply) = oneshot::channel();
        let writer = tokio::spawn(async move {
            let large = "x".repeat(2 * PIPE_BYTES);
            {
                let mut send = pin!(tx.send_text(&large));
                assert!(poll!(&mut send).is_pending());
                written.send(()).unwrap();
                if cancel_send {
                    reply.await.unwrap();
                } else {
                    assert!(matches!(send.await, Err(WebSocketError::Closed)));
                }
            }

            assert!(matches!(
                tx.send_text(&large).await,
                Err(WebSocketError::Closed)
            ));

            tx
        });

        partial.await.unwrap();
        peer.close(None).await.unwrap();
        let reader = tokio::spawn(async move {
            {
                let mut read = pin!(rx.recv_text());
                // The close reply cannot fit behind the prefix already in the pipe.
                assert!(poll!(&mut read).is_pending());
                closing.send(()).unwrap();
                if cancel_send {
                    assert!(matches!(read.await, Err(WebSocketError::Closed)));
                }
            }

            assert!(matches!(rx.recv_text().await, Err(WebSocketError::Closed)));

            rx
        });

        // Keep both handles alive. Cancellation alone must release the underlying stream.
        let _tx = timeout(TIMEOUT, writer).await.unwrap().unwrap();
        let _rx = timeout(TIMEOUT, reader).await.unwrap().unwrap();
        let mut prefix = Vec::new();
        timeout(TIMEOUT, peer.get_mut().read_to_end(&mut prefix))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(prefix.len(), PIPE_BYTES);
    }
}

#[tokio::test]
async fn a_stream_of_pings_cannot_starve_an_independent_sender() {
    timeout(TIMEOUT, async {
        let (socket, mut peer) = connect().await.unwrap();
        let (mut tx, mut rx) = socket.split();
        let (armed, waiting) = oneshot::channel();
        let mut writer = tokio::spawn(async move {
            let large = "x".repeat(2 * PIPE_BYTES);
            let mut send = pin!(tx.send_text(&large));
            assert!(poll!(&mut send).is_pending());
            armed.send(()).unwrap();
            send.await.unwrap();
        });

        waiting.await.unwrap();
        let reader = tokio::spawn(async move { rx.recv_text().await });
        // Fill the return path many times before making any room for the blocked send.
        send_pings(&mut peer, MANY_PINGS).await.unwrap();
        let (mut pings, mut output) = peer.split();
        let flood = async {
            loop {
                tokio::select! {
                    biased;
                    result = &mut writer => break result.unwrap(),
                    sent = pings.send(ping(b'x')) => sent.unwrap(),
                }
            }
        };

        let drain = async {
            let expected = Frame::text("x".repeat(2 * PIPE_BYTES));
            assert_eq!(output.next().await.unwrap().unwrap(), expected);
            assert_eq!(output.next().await.unwrap().unwrap(), pong(b'f'));
        };

        tokio::join!(flood, drain);

        let note = sample_text("done");
        pings.send(Frame::text(note.clone())).await.unwrap();
        assert_eq!(reader.await.unwrap().unwrap(), Some(note));
    })
    .await
    .unwrap();
}
