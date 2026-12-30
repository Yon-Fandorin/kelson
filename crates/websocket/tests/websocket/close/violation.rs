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
        error::ProtocolError,
        protocol::{Role, frame::coding::CloseCode},
    },
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    task::{coop::consume_budget, yield_now},
};

use crate::{
    gate::{FlushGate, gated_connection, release_writes},
    support::{
        PIPE_BYTES, WakeCount, assert_next_frames, close_frame, connect, message_at_small_limit,
        poll_bounded, pong, send_pings,
    },
};

#[tokio::test(start_paused = true)]
async fn recv_reports_the_violation_without_waiting_for_a_close_reply() {
    // The first text frame lacks a mask. The second uses a zero mask and invalid UTF-8.
    for (frame, code) in [
        (&b"\x81\x00"[..], CloseCode::Protocol),
        (&b"\x81\x81\0\0\0\0\xff"[..], CloseCode::Invalid),
    ] {
        let (mut server, mut peer) = connect().await.unwrap();
        peer.get_mut().write_all(frame).await.unwrap();
        let Poll::Ready(Err(error)) = poll!(pin!(server.recv_text())) else {
            panic!("expected an immediate transport error for {code}");
        };

        assert!(matches!(
            (code, error),
            (
                CloseCode::Protocol,
                WebSocketError::Protocol(ProtocolError::UnmaskedFrameFromClient)
            ) | (CloseCode::Invalid, WebSocketError::InvalidUtf8)
        ));
        assert!(matches!(
            server.recv_text().await,
            Err(WebSocketError::Closed)
        ));
        assert_next_frames(&mut peer, [close_frame(code, "")]).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_blocked_or_failed_close_does_not_delay_or_replace_the_read_error() {
    for flush in [FlushGate::Blocked, FlushGate::ResetOnce] {
        let (mut socket, mut peer, gate) =
            gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
                .await
                .unwrap();
        gate.borrow_mut().flush = flush;
        peer.get_mut().write_all(b"\x81\x00").await.unwrap();

        let result = poll!(pin!(socket.recv_text()));
        assert!(
            matches!(
                &result,
                Poll::Ready(Err(WebSocketError::Protocol(
                    ProtocolError::UnmaskedFrameFromClient
                )))
            ),
            "{result:?}"
        );
        assert!(matches!(
            socket.recv_text().await,
            Err(WebSocketError::Closed)
        ));
        assert_next_frames(&mut peer, [close_frame(CloseCode::Protocol, "")]).await;
    }
}

#[tokio::test]
async fn a_used_up_task_budget_does_not_drop_the_close_code() {
    // Reading takes one unit of the budget, so one of these leaves none for the write.
    for spent in 0..=128 {
        let (mut server, mut peer) = connect().await.unwrap();
        peer.get_mut().write_all(b"\x81\x00").await.unwrap();
        yield_now().await;
        for _ in 0..spent {
            consume_budget().await;
        }

        let received = server.recv_text().await;
        assert!(
            matches!(received, Err(WebSocketError::Protocol(_))),
            "{spent}: {received:?}"
        );
        let close = peer.next().await.unwrap().unwrap();
        assert_eq!(close, close_frame(CloseCode::Protocol, ""), "{spent}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_close_for_bad_input_follows_a_partial_send_and_its_pongs() {
    let (message, limit) = message_at_small_limit();
    for (allowance, with_pongs, release) in [
        (8, false, true),
        (8, true, true),
        (8, true, false),
        // Nothing of the send is written, so no close can follow it.
        (0, false, false),
    ] {
        let case = format!("allowance {allowance}, pongs {with_pongs}, release {release}");
        let (socket, mut peer, gate) = gated_connection(Role::Server, limit, PIPE_BYTES)
            .await
            .unwrap();
        let (mut tx, mut rx) = socket.split();
        gate.borrow_mut().allowance = Some(allowance);
        let mut send = pin!(tx.send_text(&message));
        let wakes = Arc::new(WakeCount::default());
        let waker = Waker::from(Arc::clone(&wakes));
        let mut context = Context::from_waker(&waker);
        assert!(send.as_mut().poll(&mut context).is_pending());
        assert_eq!(gate.borrow().allowance, Some(0));

        if with_pongs {
            send_pings(&mut peer, 3).await.unwrap();
        }

        peer.send(Frame::text(" ".repeat(limit + 1))).await.unwrap();
        if release {
            release_writes(&gate).unwrap();
        }

        let received = poll_bounded(pin!(rx.recv_text())).await;
        assert!(
            matches!(&received, Some(Err(WebSocketError::MessageTooLarge))),
            "{case}: {received:?}"
        );
        assert!(wakes.get() > 0, "{case}");
        assert!(
            matches!(
                send.as_mut().poll(&mut context),
                Poll::Ready(Err(WebSocketError::Closed))
            ),
            "{case}"
        );
        assert!(
            matches!(rx.recv_text().await, Err(WebSocketError::Closed)),
            "{case}"
        );

        if release {
            assert_next_frames(&mut peer, [Frame::text(message.clone())]).await;
            if with_pongs {
                assert_next_frames(&mut peer, [pong(b'f'), pong(b'l')]).await;
            }

            assert_next_frames(&mut peer, [close_frame(CloseCode::Size, "")]).await;
        } else {
            let mut prefix = Vec::new();
            peer.get_mut().read_to_end(&mut prefix).await.unwrap();
            assert_eq!(prefix.len(), allowance, "{case}");
        }
    }
}
