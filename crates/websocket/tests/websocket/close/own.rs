use std::{pin::pin, task::Poll};

use futures_util::{SinkExt, StreamExt, poll};
use kelson_websocket::{
    WebSocketError,
    tungstenite::{
        Message as Frame,
        protocol::{Role, frame::coding::CloseCode},
    },
};
use tokio::{task::yield_now, time::timeout};

use super::support::is_reset_without_close;
use crate::{
    gate::{FlushGate, gated_connection},
    support::{
        PIPE_BYTES, ROOMY_PIPE_BYTES, SPARE_POLLS, TIMEOUT, assert_next_frames,
        assert_stream_dropped, close_frame, connect, pair, ping, sample_text,
    },
};

#[tokio::test]
async fn server_close_waits_for_the_peer_reply() {
    timeout(TIMEOUT, async {
        let (server, mut client) = connect().await.unwrap();
        let mut close = pin!(server.close());
        assert!(poll!(close.as_mut()).is_pending());
        // Frames that the peer sent before its reply do not finish the close.
        let late = sample_text("late");
        client.send(Frame::text(late.clone())).await.unwrap();
        client.send(ping(b'p')).await.unwrap();
        for _ in 0..2 + SPARE_POLLS {
            assert!(poll!(close.as_mut()).is_pending());
            yield_now().await;
        }

        assert_eq!(client.next().await.unwrap().unwrap(), Frame::Close(None));

        client.flush().await.unwrap();
        close.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn close_with_keeps_the_longest_reason_that_fits() {
    timeout(TIMEOUT, async {
        for (code, expected, suffix) in [
            (CloseCode::Away, format!("{}끝", "x".repeat(120)), "!"),
            (CloseCode::from(4001), "x".repeat(121), "끝"),
        ] {
            let (socket, mut peer) = connect().await.unwrap();
            let reason = format!("{expected}{suffix}");
            let mut close = pin!(socket.close_with(code.into(), &reason));
            assert!(poll!(&mut close).is_pending());
            assert_next_frames(&mut peer, [close_frame(code, &expected)]).await;
            assert!(poll!(&mut close).is_pending());
            peer.flush().await.unwrap();
            close.await.unwrap();
        }
    })
    .await
    .unwrap();
}

// A transport may hold a second flush until the peer reads more. The close was sent, so its
// reply must still end the wait.
#[tokio::test(start_paused = true)]
async fn a_close_needs_only_one_flush() {
    for status in [None, Some((CloseCode::Away, "restarting"))] {
        let (socket, mut peer, gate) =
            gated_connection(Role::Server, kelson_websocket::MAX_MESSAGE_SIZE, PIPE_BYTES)
                .await
                .unwrap();
        gate.borrow_mut().flush = FlushGate::BlockedAfterOne;
        let close = async {
            match status {
                Some((code, reason)) => socket.close_with(code.into(), reason).await,
                None => socket.close().await,
            }
        };

        let reply = async {
            let frame = peer.next().await.unwrap().unwrap();
            peer.flush().await.unwrap();

            frame
        };

        let (closed, frame) = timeout(TIMEOUT, async { tokio::join!(close, reply) })
            .await
            .unwrap();
        closed.unwrap();
        let expected = status.map_or(Frame::Close(None), |(code, reason)| {
            close_frame(code, reason)
        });

        assert_eq!(frame, expected);
    }
}

#[tokio::test(start_paused = true)]
async fn close_with_rejects_disallowed_wire_codes_without_sending_them() {
    for code in [1005, 1006, 1015, 2000, 5000] {
        let (socket, mut peer) = connect().await.unwrap();
        let (tx, mut rx) = socket.split();
        let result = poll!(pin!(tx.close_with(code, "invalid")));
        assert!(
            matches!(
                &result, Poll::Ready(Err(WebSocketError::InvalidCloseCode(value))) if *value == code
            ),
            "{code}: {result:?}"
        );
        assert!(matches!(rx.recv_text().await, Err(WebSocketError::Closed)));
        assert_stream_dropped(&mut peer).await;
    }
}

#[tokio::test]
async fn a_close_fails_when_the_peer_drops_without_replying() {
    timeout(TIMEOUT, async {
        let (server, mut client) = connect().await.unwrap();
        let mut close = pin!(server.close());
        assert!(poll!(close.as_mut()).is_pending());
        assert_eq!(client.next().await.unwrap().unwrap(), Frame::Close(None));
        // The reply is queued and never flushed.
        drop(client);

        let closed = close.await;
        assert!(
            matches!(&closed, Err(error) if is_reset_without_close(error)),
            "{closed:?}"
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_closed_connection_reports_closure_before_validation() {
    timeout(TIMEOUT, async {
        let limit = 64;
        let (mut server, client) = pair(ROOMY_PIPE_BYTES, limit).await.unwrap();
        let (closed, received) = tokio::join!(client.close(), server.recv_text());
        closed.unwrap();
        assert_eq!(received.unwrap(), None);

        let large = "x".repeat(limit + 1);
        assert!(matches!(
            server.send_text(&large).await,
            Err(WebSocketError::Closed)
        ));

        let (mut tx, _rx) = server.split();
        assert!(matches!(
            tx.send_text(&large).await,
            Err(WebSocketError::Closed)
        ));
        assert!(matches!(tx.close().await, Err(WebSocketError::Closed)));
    })
    .await
    .unwrap();
}
