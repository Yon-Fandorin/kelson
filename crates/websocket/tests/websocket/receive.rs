//! Tests message decoding, cancellation and ping handling while receiving WebSocket frames.

use std::{
    pin::pin,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use futures_util::{SinkExt, StreamExt, poll};
use kelson_websocket::{
    WebSocketError,
    tungstenite::{
        Message as Frame,
        protocol::{
            Role,
            frame::{
                Frame as Fragment,
                coding::{Data, OpCode},
            },
        },
    },
};
use tokio::{io::duplex, time::timeout};

use super::{
    gate::{FlushGate, gated_connection, release_writes},
    support::{
        PIPE_BYTES, TIMEOUT, WakeCount, assert_next_frames, assert_receives, assert_stream_dropped,
        connect, ping, poll_bounded, pong, sample_text, upgrade_with_limit,
    },
};

#[tokio::test]
async fn a_binary_message_leaves_the_following_texts_unchanged() {
    timeout(TIMEOUT, async {
        let (mut server, mut client) = connect().await.unwrap();
        // Browsers may send a pong that answers no ping.
        client.send(Frame::Pong(vec![7].into())).await.unwrap();
        client.send(Frame::Ping(vec![42].into())).await.unwrap();
        client.send(Frame::binary(b"{}".to_vec())).await.unwrap();
        client.send(Frame::text("{}\n{}")).await.unwrap();
        let raw = "  {\n  \"amount\": 1.00 }\n";
        client.send(Frame::text(raw)).await.unwrap();

        assert!(matches!(
            server.recv_text().await,
            Err(WebSocketError::Binary)
        ));
        assert_eq!(server.recv_text().await.unwrap().as_deref(), Some("{}\n{}"));
        assert_eq!(server.recv_text().await.unwrap().as_deref(), Some(raw));
        assert_eq!(
            client.next().await.unwrap().unwrap(),
            Frame::Pong(vec![42].into())
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn fragmented_text_survives_receive_cancellation() {
    timeout(TIMEOUT, async {
        let (mut server, mut client) = connect().await.unwrap();
        let first = Fragment::message(b"first ".to_vec(), OpCode::Data(Data::Text), false);
        client.send(Frame::Frame(first)).await.unwrap();
        let mut context = Context::from_waker(Waker::noop());
        assert!(pin!(server.recv_text()).poll(&mut context).is_pending());

        let last = Fragment::message(b"second".to_vec(), OpCode::Data(Data::Continue), true);
        client.send(Frame::Frame(last)).await.unwrap();
        assert_eq!(
            server.recv_text().await.unwrap(),
            Some("first second".to_owned())
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn pending_pong_allows_reads_and_keeps_only_the_latest_waiting_reply() {
    timeout(TIMEOUT, async {
        let (server, client) = duplex(512);
        let limit = 64;
        let (mut server, mut client) = upgrade_with_limit(server, client, limit).await.unwrap();
        let mut context = Context::from_waker(Waker::noop());

        // Four 127-byte replies and 4 bytes of the fifth fit. Each receive reads one ping and is
        // then cancelled.
        for tag in 0..=6 {
            client.send(ping(tag)).await.unwrap();
            assert!(pin!(server.recv_text()).poll(&mut context).is_pending());
        }

        // Rejecting a send before I/O must leave both pending replies in place.
        assert!(matches!(
            server.send_text("x".repeat(limit + 1)).await,
            Err(WebSocketError::SendTooLarge)
        ));

        // Pings 5 and 6 and this message take less than 512 bytes, so the client can write all
        // three even if the server stops reading.
        let ready = sample_text("ready");
        client.send(Frame::text(ready.clone())).await.unwrap();
        assert_receives(&mut server, &ready).await;

        assert_next_frames(&mut client, (0..4).map(pong)).await;
        let follow_up = sample_text("follow_up");
        let sent = poll_bounded(pin!(server.send_text(&follow_up))).await;
        assert!(
            matches!(sent, Some(Ok(()))),
            "expected a finished send, got {sent:?}"
        );
        drop(server);

        // The reply to ping 6 replaced the waiting reply to ping 5.
        let frames = [pong(4), pong(6), Frame::text(follow_up.clone())];
        assert_next_frames(&mut client, frames).await;
        assert_stream_dropped(&mut client).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn recv_coalesces_pings_while_only_the_flush_is_blocked() {
    timeout(TIMEOUT, async {
        let (mut socket, mut peer, gate) =
            gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
                .await
                .unwrap();
        {
            let mut state = gate.borrow_mut();
            state.flush = FlushGate::Blocked;
            state.recorded_writes = Some(Vec::new());
        }

        for fill in *b"abc" {
            peer.send(ping(fill)).await.unwrap();
        }

        let ready = sample_text("ready");
        peer.send(Frame::text(ready.clone())).await.unwrap();
        assert_receives(&mut socket, &ready).await;
        assert_eq!(
            gate.borrow().recorded_writes,
            Some(vec![server_pong_bytes(b'a')])
        );

        // A new waker tells these wakes apart from the ones that earlier yields scheduled.
        gate.borrow_mut().waker = None;
        let wakes = Arc::new(WakeCount::default());
        let waker = Waker::from(Arc::clone(&wakes));
        let mut context = Context::from_waker(&waker);
        let again = sample_text("again");
        {
            let mut receive = pin!(socket.recv_text());
            assert!(receive.as_mut().poll(&mut context).is_pending());
            assert!(gate.borrow().waker.is_some());
            assert_eq!(wakes.get(), 0);
            release_writes(&gate).unwrap();
            assert!(wakes.get() > 0);

            // The released flush lets the pong for `c` out, and the read waits.
            assert!(receive.as_mut().poll(&mut context).is_pending());
            assert_eq!(
                gate.borrow().recorded_writes,
                Some(vec![server_pong_bytes(b'a'), server_pong_bytes(b'c')])
            );
            let woken = wakes.get();
            peer.send(Frame::text(again.clone())).await.unwrap();
            assert!(wakes.get() > woken);
            let received = receive.as_mut().poll(&mut context);
            assert!(
                matches!(&received, Poll::Ready(Ok(Some(message))) if *message == again),
                "expected {again:?}, got {received:?}"
            );
        }

        drop(socket);

        assert_next_frames(&mut peer, [pong(b'a'), pong(b'c')]).await;
        assert_stream_dropped(&mut peer).await;
    })
    .await
    .unwrap();
}

// Returns the bytes of the server's pong frame for `ping(fill)`.
fn server_pong_bytes(fill: u8) -> Vec<u8> {
    [[0x8a, 125].as_slice(), &[fill; 125]].concat()
}

#[tokio::test]
async fn yielding_after_a_ping_does_not_wake_a_blocked_sender() {
    let (socket, mut peer) = connect().await.unwrap();
    let (mut tx, mut rx) = socket.split();
    let large = "x".repeat(2 * PIPE_BYTES);
    let mut send = pin!(tx.send_text(&large));
    let wakes = Arc::new(WakeCount::default());
    let waker = Waker::from(Arc::clone(&wakes));
    assert!(
        send.as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );

    peer.send(ping(1)).await.unwrap();
    assert!(poll!(pin!(rx.recv_text())).is_pending());
    assert_eq!(wakes.get(), 0);

    let frames = [Frame::text(large.clone()), pong(1)];
    let (sent, ()) = timeout(TIMEOUT, async {
        tokio::join!(send, assert_next_frames(&mut peer, frames))
    })
    .await
    .unwrap();
    sent.unwrap();
}

#[cfg(feature = "json")]
#[tokio::test]
async fn consecutive_json_types_and_text_share_the_next_message() {
    use std::error::Error as _;

    let (mut socket, mut peer) = connect().await.unwrap();
    peer.send(Frame::text("[1,2]")).await.unwrap();
    peer.send(Frame::text("true")).await.unwrap();
    peer.send(Frame::text(" \n \"private\"")).await.unwrap();
    peer.send(Frame::text("{")).await.unwrap();
    peer.send(Frame::text("  1.00\n")).await.unwrap();

    assert_eq!(socket.recv_json::<[u8; 2]>().await.unwrap(), Some([1, 2]));
    assert_eq!(socket.recv_json::<bool>().await.unwrap(), Some(true));
    let (_, mut rx) = socket.split();
    let error = rx.recv_json::<u8>().await.unwrap_err();
    assert!(
        matches!(
            error,
            WebSocketError::Decode {
                line: 2,
                column: 10
            }
        ),
        "{error:?}"
    );
    assert!(!format!("{error:?} {error}").contains("private"));
    assert!(error.source().is_none());
    assert!(matches!(
        rx.recv_json::<bool>().await,
        Err(WebSocketError::Decode { .. })
    ));
    assert_eq!(rx.recv_text().await.unwrap().as_deref(), Some("  1.00\n"));
}
