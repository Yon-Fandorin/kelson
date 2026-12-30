use std::{io, pin::pin, time::Duration};

use futures_util::{StreamExt, poll};
use kelson_websocket::{
    WebSocketError,
    tungstenite::{Message as Frame, protocol::Role},
};
use tokio::{task::yield_now, time::timeout};

use super::support::maximum_close;
use crate::{
    gate::{FlushGate, gated_connection, release_writes},
    late_pong::{FIRST_BATCH_BYTES, LATE_PONG_SENT_BYTES, send_until_late_pong},
    support::{
        MANY_PINGS, PINGS_PIPE_BYTES, PIPE_BYTES, SERVER_PONG_BYTES, SMALL_LIMIT_BYTES,
        SPARE_POLLS, TIMEOUT, assert_next_frames, assert_stream_dropped, is_io_error,
        message_at_small_limit, poll_bounded, pong, send_pings,
    },
};

#[tokio::test]
async fn duplex_send_preserves_the_last_pong_before_close() {
    timeout(TIMEOUT, async {
        let (message, limit) = message_at_small_limit();
        let text = Frame::text(message.clone());

        for (role, close) in [
            (Role::Server, None),
            (Role::Server, Some(maximum_close())),
            (Role::Client, None),
            (Role::Client, Some(maximum_close())),
        ] {
            let case = format!("{role:?}, close {close:?}");
            let (socket, mut peer, gate) = gated_connection(role, limit, PINGS_PIPE_BYTES)
                .await
                .unwrap();
            gate.borrow_mut().blocked = true;
            let (mut tx, mut rx) = socket.split();
            assert_eq!(rx.peer_close_code(), None);

            let sent = {
                let mut send = pin!(tx.send_text(&message));
                assert!(poll!(send.as_mut()).is_pending());
                assert!(gate.borrow().waker.is_some());

                send_pings(&mut peer, MANY_PINGS).await.unwrap();
                peer.close(close.clone()).await.unwrap();

                let mut read = pin!(rx.recv_text());
                // Reach the close reply while output is still blocked.
                for _ in 0..MANY_PINGS + 1 + SPARE_POLLS {
                    assert!(poll!(read.as_mut()).is_pending());
                    yield_now().await;
                }

                release_writes(&gate).unwrap();
                let result = poll_bounded(send.as_mut()).await;
                assert_eq!(read.await.unwrap(), None);

                result
            };

            assert!(
                matches!(sent, Some(Err(WebSocketError::Closed))),
                "{case}: {sent:?}"
            );
            let received = poll_bounded(pin!(rx.recv_text())).await;
            assert!(
                matches!(received, Some(Err(WebSocketError::Closed))),
                "{case}: {received:?}"
            );

            assert_eq!(
                rx.peer_close_code(),
                close.as_ref().map(|frame| u16::from(frame.code))
            );
            let close = Frame::Close(close);
            assert_next_frames(&mut peer, [text.clone(), pong(b'f'), pong(b'l'), close]).await;
            // The stream ends while the connection value is still alive. Only a client peer waits
            // for that end, so the `Role::Server` cases are the ones that check it.
            let end = poll_bounded(pin!(peer.next())).await;
            assert!(
                matches!(end, Some(None)),
                "{case}: the stream did not end, got {end:?}"
            );
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn duplex_send_reports_a_reset_while_buffering_the_close_reply() {
    timeout(TIMEOUT, async {
        let (message, limit) = message_at_small_limit();
        // A client masks its frames with four more bytes.
        for (role, mask_bytes) in [(Role::Server, 0), (Role::Client, 4)] {
            // The text frame has a four-byte header, and the close frame holds two header bytes
            // and the 125 bytes of `maximum_close`.
            let text_frame_bytes = 4 + mask_bytes + SMALL_LIMIT_BYTES;
            let close_frame_bytes = 2 + mask_bytes + 125;
            let (socket, mut peer, gate) = gated_connection(role, limit, PIPE_BYTES).await.unwrap();
            let combined_bytes = text_frame_bytes + close_frame_bytes;
            {
                let mut state = gate.borrow_mut();
                state.blocked = true;
                state.reset_write_len = Some(combined_bytes);
                state.recorded_writes = Some(Vec::new());
            }

            let (mut tx, mut rx) = socket.split();
            let sent = {
                let mut send = pin!(tx.send_text(&message));
                assert!(poll!(send.as_mut()).is_pending(), "{role:?}");
                assert!(gate.borrow().waker.is_some(), "{role:?}");
                peer.close(Some(maximum_close())).await.unwrap();

                let mut read = pin!(rx.recv_text());
                assert!(poll!(read.as_mut()).is_pending());

                poll_bounded(send.as_mut()).await.unwrap_or_else(|| {
                    panic!(
                        "{role:?}: combined write must finish the send while the gate is blocked"
                    )
                })
            };

            assert!(
                matches!(&sent, Err(error) if is_io_error(error, io::ErrorKind::ConnectionReset)),
                "{role:?}: expected a connection reset for the combined write, got {sent:?}"
            );
            assert!(
                matches!(rx.recv_text().await, Err(WebSocketError::Closed)),
                "{role:?}"
            );

            let state = gate.borrow();
            let attempts = state.recorded_writes.as_ref().unwrap();
            assert_eq!(attempts.len(), 1, "{role:?}");
            assert_eq!(attempts[0].len(), combined_bytes, "{role:?}");
            assert_eq!(attempts[0][0], 0x81, "{role:?}");
            assert_eq!(attempts[0][text_frame_bytes], 0x88, "{role:?}");
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_single_flush_reset_before_the_close_reply_fails_the_send() {
    timeout(TIMEOUT, async {
        let (message, limit) = message_at_small_limit();
        for role in [Role::Server, Role::Client] {
            let (socket, mut peer, gate) = gated_connection(role, limit, PIPE_BYTES).await.unwrap();
            let (mut tx, mut rx) = socket.keep_alive_timeout(Duration::from_secs(30)).split();
            gate.borrow_mut().blocked = true;
            let mut send = pin!(tx.send_text(&message));
            assert!(poll!(&mut send).is_pending());

            // Pacing flushes the stream before writing the message and close reply together.
            peer.close(Some(maximum_close())).await.unwrap();
            gate.borrow_mut().flush = FlushGate::ResetOnce;
            let mut read = pin!(rx.recv_text());
            assert!(poll!(&mut read).is_pending(), "{role:?}");
            assert!(is_io_error(
                &send.await.unwrap_err(),
                io::ErrorKind::ConnectionReset
            ));
            assert!(matches!(read.await, Err(WebSocketError::Closed)));
            assert_stream_dropped(&mut peer).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn cancelling_a_send_preserves_a_failure_already_seen_by_the_receiver() {
    timeout(TIMEOUT, async {
        let (message, limit) = message_at_small_limit();
        let (socket, mut peer, gate) = gated_connection(Role::Server, limit, PIPE_BYTES)
            .await
            .unwrap();
        let (mut tx, mut rx) = socket.split();
        let mut read = pin!(rx.recv_text());
        {
            gate.borrow_mut().blocked = true;
            let mut send = pin!(tx.send_text(&message));
            assert!(poll!(&mut send).is_pending());
            peer.close(Some(maximum_close())).await.unwrap();
            gate.borrow_mut().reset_after_read = true;
            assert!(poll!(&mut read).is_pending());
            assert!(!gate.borrow().reset_next_write);
            // Cancel before the sender can collect the reset.
        }

        assert!(is_io_error(
            &read.await.unwrap_err(),
            io::ErrorKind::ConnectionReset
        ));
        assert!(matches!(
            tx.send_text(&message).await,
            Err(WebSocketError::Closed)
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn duplex_send_reports_a_reset_in_the_pong_before_close() {
    timeout(TIMEOUT, async {
        let (message, _) = message_at_small_limit();
        let ((mut tx, mut rx, mut peer, gate), sent) = send_until_late_pong(|gate| {
            gate.allowance = Some(FIRST_BATCH_BYTES + LATE_PONG_SENT_BYTES);
        })
        .await
        .unwrap();
        sent.unwrap();
        assert_eq!(gate.borrow().allowance, Some(0));

        let next_sent = {
            let mut send = pin!(tx.send_text(&message));
            assert!(poll!(send.as_mut()).is_pending());
            // The close is the next input, so the first write after its read meets the reset.
            gate.borrow_mut().reset_after_read = true;
            peer.close(Some(maximum_close())).await.unwrap();
            assert!(poll!(pin!(rx.recv_text())).is_pending());

            poll_bounded(send.as_mut()).await
        };

        assert!(
            matches!(
                &next_sent,
                Some(Err(error)) if is_io_error(error, io::ErrorKind::ConnectionReset)
            ),
            "expected a connection reset before the close reply, got {next_sent:?}"
        );
        let received = poll_bounded(pin!(rx.recv_text())).await;
        assert!(
            matches!(received, Some(Err(WebSocketError::Closed))),
            "expected a closed connection, got {received:?}"
        );
        // The only attempt is the rest of the late pong.
        let rest = vec![b'l'; SERVER_PONG_BYTES - LATE_PONG_SENT_BYTES];
        assert_eq!(gate.borrow().recorded_writes, Some(vec![rest]));
    })
    .await
    .unwrap();
}
