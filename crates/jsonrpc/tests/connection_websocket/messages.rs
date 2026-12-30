//! Tests WebSocket message delivery and the configured message limits.

use std::{io, num::NonZeroUsize, pin::pin, time::Duration};

use kelson_jsonrpc::{
    CodecError, Connection, ConnectionError, Incoming, Message, MessageLimit, RawJson, decode,
    encode,
    websocket::{Connector, WebSocket},
};
use serde_json::{Value, json};
use tokio::{
    io::{DuplexStream, duplex},
    time::timeout,
};

#[tokio::test]
async fn a_blocked_write_still_receives_large_peer_messages() {
    timeout(Duration::from_secs(5), async {
        let (client, mut server) = pair(1024, MessageLimit::default()).await;

        let payload = json!(["x".repeat(65536)]);
        let note = Message::Notification {
            method: "note".into(),
            params: Some(RawJson::new(&payload).unwrap()),
        };
        let peer = async {
            server.send_text(encode(&note).unwrap()).await.unwrap();
            let Message::Request { id, params, .. } = receive(&mut server).await else {
                panic!("expected request")
            };
            assert_eq!(params.unwrap().parse(), Ok(payload.clone()));

            let reply = Message::Success {
                id,
                result: RawJson::new(&true).unwrap(),
            };
            server.send_text(encode(&reply).unwrap()).await.unwrap();
        };

        let (result, ()) = tokio::join!(client.call::<Value>("upload", &payload), peer);

        assert_eq!(result.unwrap(), true);
        assert_eq!(
            client.recv().await.unwrap(),
            notification("note", Some(payload))
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_failed_write_delivers_the_notifications_and_reply_that_already_arrived() {
    timeout(Duration::from_secs(5), async {
        let (client, mut server) = pair(4096, MessageLimit::default()).await;
        let mut stream = client.call_stream("prompt", ()).await.unwrap();
        let Message::Request { id, .. } = receive(&mut server).await else {
            panic!("expected the request");
        };

        let note = Message::Notification {
            method: "update".into(),
            params: None,
        };
        for _ in 0..3 {
            server.send_text(encode(&note).unwrap()).await.unwrap();
        }

        let result = RawJson::new("done").unwrap();
        server
            .send_text(encode(&Message::Success { id, result }).unwrap())
            .await
            .unwrap();
        drop(server);
        let sent = client.notify(&json!({"method":"late"})).await;
        assert!(
            matches!(sent, Err(ConnectionError::WebSocket(_))),
            "{sent:?}"
        );

        for _ in 0..3 {
            assert_eq!(
                stream.recv().await.unwrap(),
                Some(notification("update", None))
            );
        }

        assert_eq!(stream.recv().await.unwrap(), None);
        assert_eq!(stream.reply::<String>().unwrap(), "done");
        assert!(matches!(
            client.recv().await,
            Err(ConnectionError::WebSocket(_))
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_websocket_client_uses_the_socket_limit() {
    timeout(Duration::from_secs(5), async {
        let limit = MessageLimit::new(256).unwrap();
        let (client, mut server) = pair(4096, limit).await;

        let invalid = json!({"method":"invalid", "params":false});
        assert!(matches!(
            client.notify(&invalid).await,
            Err(ConnectionError::Invalid(CodecError::InvalidMessage))
        ));
        let large = json!({"method": "big", "params": ["x".repeat(300)]});
        assert!(matches!(
            client.notify(&large).await,
            Err(ConnectionError::Invalid(CodecError::TooLarge))
        ));
        let peer = async {
            let Message::Request { id, .. } = receive(&mut server).await else {
                panic!("expected request")
            };
            server
                .send_text(
                    encode(&Message::Success {
                        id,
                        result: RawJson::new(&true).unwrap(),
                    })
                    .unwrap(),
                )
                .await
                .unwrap();
        };

        let (result, ()) = tokio::join!(client.call::<Value>("small", ()), peer);
        assert_eq!(result.unwrap(), true);
        server.send_text(" ".repeat(257)).await.unwrap();
        assert!(matches!(
            client.recv().await,
            Err(ConnectionError::MessageTooLarge)
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_zero_socket_limit_is_invalid_for_rpc() {
    let (a, b) = duplex(1024);
    let (socket, server) = tokio::join!(
        Connector::default()
            .max_message_size(0)
            .connect_stream(a, "ws://localhost/"),
        WebSocket::accept(b, &[])
    );
    let _peer = server.unwrap();
    let error = Connection::from_websocket(socket.unwrap()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert!(
        error
            .get_ref()
            .unwrap()
            .is::<kelson_jsonrpc::InvalidMessageLimit>()
    );
}

#[tokio::test]
async fn a_message_without_jsonrpc_is_received_only_when_allowed() {
    timeout(Duration::from_secs(5), async {
        for allowed in [false, true] {
            let (a, b) = duplex(1024);
            let (socket, server) = tokio::join!(
                Connector::default().connect_stream(a, "ws://localhost/"),
                WebSocket::accept(b, &[])
            );
            let mut builder = Connection::builder();
            if allowed {
                builder = builder.allow_missing_jsonrpc();
            }
            let client = builder.build_from_websocket(socket.unwrap()).unwrap();
            let mut server = server.unwrap();
            let answer = async {
                let Message::Request { id, .. } = receive(&mut server).await else {
                    panic!("expected request")
                };
                server
                    .send_text(json!({"id":id,"result":true}).to_string())
                    .await
                    .unwrap();
            };
            let (result, ()) = tokio::join!(client.call::<bool>("hello", ()), answer);
            if allowed {
                assert!(result.unwrap());
            } else {
                assert!(
                    matches!(
                        result,
                        Err(ConnectionError::Decode(CodecError::InvalidMessage))
                    ),
                    "{result:?}"
                );
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_duplex_send_reads_a_message_without_jsonrpc_only_when_allowed() {
    timeout(Duration::from_secs(5), async {
        for (allowed, text, expected) in [
            (
                false,
                r#"{"method":"ready"}"#,
                Some(CodecError::InvalidMessage),
            ),
            (true, r#"{"method":"ready"}"#, None),
            (true, "{}", Some(CodecError::InvalidMessage)),
            (true, "{}\n{}", Some(CodecError::InvalidJson)),
        ] {
            let (a, b) = duplex(1024);
            let (socket, server) = tokio::join!(
                Connector::default().connect_stream(a, "ws://localhost/"),
                WebSocket::accept(b, &[])
            );
            let mut builder = Connection::builder();
            if allowed {
                builder = builder.allow_missing_jsonrpc();
            }
            let client = builder.build_from_websocket(socket.unwrap()).unwrap();
            let mut server = server.unwrap();
            let large = json!({"method":"bulk","params":["x".repeat(65536)]});
            let mut sent = pin!(client.notify(&large));
            assert!(
                timeout(Duration::from_millis(10), sent.as_mut())
                    .await
                    .is_err()
            );
            server.send_text(text).await.unwrap();
            let result = client.recv().await;
            if let Some(expected) = expected {
                assert!(
                    matches!(result, Err(ConnectionError::Decode(error)) if error == expected),
                    "{text}: {result:?}"
                );
                assert!(
                    matches!(sent.await, Err(ConnectionError::Decode(error)) if error == expected),
                    "{text}"
                );
            } else {
                assert!(
                    matches!(result, Ok(Incoming::Notification {method,..}) if method=="ready")
                );
                let (sent, received) = tokio::join!(sent, receive(&mut server));
                sent.unwrap();
                assert!(
                    matches!(received, Message::Notification { method, .. } if method == "bulk")
                );
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_websocket_send_completes_only_after_the_message_is_flushed() {
    timeout(Duration::from_secs(5), async {
        let (client, mut server) = pair(1024, MessageLimit::default()).await;

        // The pipe holds 1 KiB, so the send waits for the peer to read.
        let bulk = json!({"method": "bulk", "params": ["x".repeat(65536)]});
        let mut sent = pin!(client.notify(&bulk));
        assert!(
            timeout(Duration::from_millis(50), sent.as_mut())
                .await
                .is_err()
        );
        let (result, received) = tokio::join!(sent, receive(&mut server));
        result.unwrap();
        assert!(matches!(
            received,
            Message::Notification { method, .. } if method == "bulk"
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_waiting_receiver_drains_a_burst_larger_than_the_queue() {
    timeout(Duration::from_secs(5), async {
        let (a, b) = duplex(65536);
        let (client, server) = tokio::join!(
            Connector::default().connect_stream(a, "ws://localhost/"),
            WebSocket::accept(b, &[])
        );
        let capacity = NonZeroUsize::new(32).unwrap();
        let client = Connection::builder()
            .receive_buffer_capacity(capacity)
            .build_from_websocket(client.unwrap())
            .unwrap();
        let mut server = server.unwrap();
        let burst = 2 * capacity.get();
        let note = |n| Message::Notification {
            method: "note".into(),
            params: Some(RawJson::new(&[n]).unwrap()),
        };

        let receive = async {
            for n in 0..burst {
                assert_eq!(
                    client.recv().await.unwrap(),
                    notification("note", Some(json!([n])))
                );
            }
        };

        let send = async {
            for n in 0..burst {
                server.send_text(encode(&note(n)).unwrap()).await.unwrap();
            }
        };

        tokio::join!(receive, send);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_call_stream_to_any_peer_gets_the_notifications_after_its_request() {
    timeout(Duration::from_secs(5), async {
        let (client, mut server) = pair(64 * 1024, MessageLimit::default()).await;
        let mut stream = client.call_stream("prompt", ()).await.unwrap();
        let Message::Request { id, .. } = receive(&mut server).await else {
            panic!("expected the request");
        };
        let update = Message::Notification {
            method: "update".into(),
            params: None,
        };
        server.send_text(encode(&update).unwrap()).await.unwrap();
        let result = RawJson::new("done").unwrap();
        server
            .send_text(encode(&Message::Success { id, result }).unwrap())
            .await
            .unwrap();

        assert_eq!(
            stream.recv().await.unwrap(),
            Some(notification("update", None))
        );
        assert_eq!(stream.recv().await.unwrap(), None);
        assert_eq!(stream.reply::<String>().unwrap(), "done");
    })
    .await
    .unwrap();
}

fn notification(method: &str, params: Option<Value>) -> Incoming {
    Incoming::Notification {
        method: method.into(),
        params: params.map(|value| RawJson::new(&value).unwrap()),
    }
}

async fn pair(capacity: usize, limit: MessageLimit) -> (Connection, WebSocket<DuplexStream>) {
    let (a, b) = duplex(capacity);
    let (client, server) = tokio::join!(
        Connector::default()
            .max_message_size(limit.get())
            .connect_stream(a, "ws://localhost/"),
        WebSocket::accept(b, &[])
    );

    (
        Connection::from_websocket(client.unwrap()).unwrap(),
        server.unwrap(),
    )
}

async fn receive(server: &mut WebSocket<DuplexStream>) -> Message {
    let text = server.recv_text().await.unwrap().unwrap();

    decode(text.as_bytes()).unwrap()
}
