//! Checks local WebSocket close requests.

use std::{pin::pin, task::Poll, time::Duration};

use futures_util::{SinkExt, StreamExt, poll};
use kelson_jsonrpc::{
    ConnectionError,
    error::{CodedError, Kind},
    websocket::{
        WebSocketError,
        tungstenite::{
            Message as Frame,
            protocol::{CloseFrame, Role, frame::coding::CloseCode},
        },
    },
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::timeout,
};
use tokio_tungstenite::{WebSocketStream, accept_async};

use super::support::{connect, raw_pair, subscribed_pair};

#[tokio::test]
async fn close_with_sends_the_code_and_the_longest_reason_that_fits() {
    timeout(Duration::from_secs(5), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/", listener.local_addr().unwrap());
        for (code, expected, suffix) in [
            (1001, format!("{}끝", "x".repeat(120)), "!"),
            (4001, "x".repeat(121), "끝"),
        ] {
            let accept = async {
                accept_async(listener.accept().await.unwrap().0)
                    .await
                    .unwrap()
            };

            let (client, mut peer) = tokio::join!(connect(&url), accept);
            let reason = format!("{expected}{suffix}");
            let mut close = pin!(client.unwrap().close_with(code, &reason));
            assert!(poll!(&mut close).is_pending());

            let frame = CloseFrame {
                code: code.into(),
                reason: expected.into(),
            };
            assert_eq!(
                peer.next().await.unwrap().unwrap(),
                Frame::Close(Some(frame))
            );
            assert!(poll!(&mut close).is_pending());
            peer.flush().await.unwrap();
            close.await.unwrap();
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn close_with_lets_a_blocked_reply_to_the_peer_finish() {
    timeout(Duration::from_secs(5), async {
        let (client, mut server) = raw_pair(8).await;
        // The reply to this unmasked close frame cannot fit in the pipe.
        server.write_all(b"\x88\x09\x03\xe8leaving").await.unwrap();
        let first = server.read_u8().await.unwrap();
        let mut close = pin!(client.close_with(1001, "restarting"));
        assert!(poll!(&mut close).is_pending());

        let mut peer =
            WebSocketStream::from_partially_read(server, vec![first], Role::Server, None).await;
        let frame = CloseFrame {
            code: CloseCode::Normal,
            reason: "leaving".into(),
        };
        assert_eq!(
            peer.next().await.unwrap().unwrap(),
            Frame::Close(Some(frame))
        );
        assert!(matches!(close.await, Err(ConnectionError::Closed)));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn close_with_finishes_the_current_write_and_discards_queued_messages() {
    timeout(Duration::from_secs(5), async {
        let (client, mut subscription, mut server) = subscribed_pair().await;
        let reader = tokio::spawn(async move { subscription.recv().await });
        let payload = json!(["x".repeat(65536)]);
        let mut stream = client.call_stream("upload", &payload).await.unwrap();
        // One byte proves the write has started. The rest cannot fit in the pipe.
        let first = server.read_u8().await.unwrap();
        let later = json!({"method": "later"});
        assert!(poll!(pin!(client.notify(&later))).is_pending());

        let mut close = pin!(client.close_with(1001, "restarting"));
        assert!(poll!(&mut close).is_pending());
        // The reader drops the subscription while the upload is still blocked.
        assert!(matches!(
            reader.await.unwrap(),
            Err(ConnectionError::Closed)
        ));
        assert!(matches!(stream.recv().await, Err(ConnectionError::Closed)));

        // Keep reading even after the pending call ends. Both messages exceed the pipe.
        let mut peer =
            WebSocketStream::from_partially_read(server, vec![first], Role::Server, None).await;
        peer.send(Frame::text(
            json!({"jsonrpc":"2.0","method":"late","params":payload}).to_string(),
        ))
        .await
        .unwrap();
        let Frame::Text(text) = peer.next().await.unwrap().unwrap() else {
            panic!("expected the complete upload");
        };

        let request: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(request["params"], payload);
        let frame = CloseFrame {
            code: CloseCode::Away,
            reason: "restarting".into(),
        };
        assert_eq!(
            peer.next().await.unwrap().unwrap(),
            Frame::Close(Some(frame))
        );
        peer.flush().await.unwrap();
        close.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn close_with_releases_senders_before_the_peer_replies() {
    const OUTGOING_CAPACITY: u64 = 32;

    timeout(Duration::from_secs(5), async {
        let (client, subscription, server) = subscribed_pair().await;
        let mut peer = WebSocketStream::from_raw_socket(server, Role::Server, None).await;

        // Fill the queue without letting the driver run. The last ack waits for room.
        let mut queued = pin!(subscription.ack(1));
        assert!(poll!(&mut queued).is_pending());
        for seq in 2..=OUTGOING_CAPACITY {
            assert!(poll!(pin!(subscription.ack(seq))).is_pending());
        }

        let mut waiting = pin!(subscription.ack(OUTGOING_CAPACITY + 1));
        assert!(poll!(&mut waiting).is_pending());
        let mut close = pin!(client.close_with(1000, "done"));
        assert!(poll!(&mut close).is_pending());

        // A new call sees the closed connection even before the driver frees a slot.
        assert!(matches!(
            poll!(pin!(subscription.ping())),
            Poll::Ready(Err(ConnectionError::Closed))
        ));
        assert!(matches!(
            peer.next().await.unwrap().unwrap(),
            Frame::Close(Some(_))
        ));
        assert!(matches!(queued.await, Err(ConnectionError::Closed)));
        assert!(matches!(waiting.await, Err(ConnectionError::Closed)));
        assert!(poll!(&mut close).is_pending());
        peer.flush().await.unwrap();
        close.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_deadline_on_close_with_releases_a_socket_waiting_for_a_reply() {
    timeout(Duration::from_secs(5), async {
        let (client, server) = raw_pair(1024).await;
        let mut peer = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        let mut close = Box::pin(client.close_with(1000, ""));
        assert!(poll!(&mut close).is_pending());
        assert!(matches!(
            peer.next().await.unwrap().unwrap(),
            Frame::Close(Some(_))
        ));

        // Leave the automatic reply unflushed. The application owns the deadline.
        assert!(timeout(Duration::from_millis(10), close).await.is_err());
        let mut remaining = Vec::new();
        peer.get_mut().read_to_end(&mut remaining).await.unwrap();
        assert!(remaining.is_empty());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn close_with_reports_a_failed_write_before_the_handshake() {
    timeout(Duration::from_secs(5), async {
        let (client, mut server) = raw_pair(1024).await;
        let mut stream = client
            .call_stream("upload", ["x".repeat(65536)])
            .await
            .unwrap();
        server.read_u8().await.unwrap();
        let mut close = pin!(client.close_with(1000, ""));
        assert!(poll!(&mut close).is_pending());
        drop(server);
        let error = close.await.unwrap_err();
        assert!(matches!(error, ConnectionError::WebSocket(_)), "{error:?}");
        assert!(matches!(stream.recv().await, Err(ConnectionError::Closed)));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn close_with_reports_a_disconnect_during_the_handshake() {
    timeout(Duration::from_secs(5), async {
        let (client, mut server) = raw_pair(1024).await;
        let mut close = pin!(client.close_with(1000, ""));
        assert!(poll!(&mut close).is_pending());
        assert_eq!(server.read_u8().await.unwrap(), 0x88);
        drop(server);
        let error = close.await.unwrap_err();
        assert!(matches!(error, ConnectionError::WebSocket(_)), "{error:?}");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn close_with_rejects_forbidden_codes_and_drops_the_connection() {
    timeout(Duration::from_secs(5), async {
        for code in [999, 1005, 1006, 1015, 2000, 5000] {
            let (client, mut server) = raw_pair(1024).await;
            let error = client.close_with(code, "invalid").await.unwrap_err();
            assert!(
                matches!(error, ConnectionError::WebSocket(WebSocketError::InvalidCloseCode(actual)) if actual == code),
                "{error:?}"
            );
            assert!(!error.is_transient());
            assert_eq!(error.kind(), Kind::Internal);
            let mut output = Vec::new();
            server.read_to_end(&mut output).await.unwrap();
            assert!(output.is_empty(), "{output:?}");
        }
    })
    .await
    .unwrap();
}
