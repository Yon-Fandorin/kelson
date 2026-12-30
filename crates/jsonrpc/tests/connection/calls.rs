//! Tests plain calls, cancellation and writes.

use std::{collections::BTreeMap, pin::pin, time::Duration};

use kelson_jsonrpc::{
    CodecError, Connection, ConnectionError, FrameError, Id, Message, ProtocolError,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    io::{self, AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

use super::support::{LIMIT, call_of, pair, pair_with, raw, request, succeed};

#[tokio::test]
async fn a_call_sends_your_params_and_reads_the_result_as_the_type_you_name() {
    #[derive(Serialize)]
    struct GetOrder {
        id: u64,
    }

    #[derive(Debug, Deserialize, PartialEq)]
    struct Order {
        total: u64,
    }

    timeout(LIMIT, async {
        let (client, mut reader, mut writer) = pair(1024);
        let peer = async {
            for result in [json!({"total": 3}), json!({"total": "secret"})] {
                let Some(Message::Request { id, params, .. }) = reader.recv().await.unwrap() else {
                    panic!("expected a request")
                };
                assert_eq!(params, Some(raw(json!({"id": 42}))));
                succeed(&mut writer, id, result).await;
            }

            let (id, _) = request(&mut reader).await;
            succeed(&mut writer, id, json!(true)).await;
        };

        let calls = async {
            let order: Order = client.call("order.get", GetOrder { id: 42 }).await.unwrap();
            assert_eq!(order, Order { total: 3 });

            let other = client
                .call::<Order>("order.get", &GetOrder { id: 42 })
                .await
                .unwrap_err();
            assert!(matches!(other, ConnectionError::Protocol), "{other:?}");
            assert!(!format!("{other} {other:?}").contains("secret"));

            // The connection stays open.
            let next: bool = client.call("next", ()).await.unwrap();
            assert!(next);
        };

        tokio::join!(peer, calls);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_call_to_a_peer_without_jsonrpc_needs_the_builder_to_allow_it() {
    timeout(LIMIT, async {
        for allowed in [false, true] {
            let mut builder = Connection::builder();
            if allowed {
                builder = builder.allow_missing_jsonrpc();
            }

            let (client, mut reader, mut writer) = pair_with(builder, 1024);
            let peer = async {
                // This reader requires the member, so the client has sent it.
                let (id, _) = request(&mut reader).await;
                let reply = format!("{}\n", json!({"id": id, "result": true}));
                writer.write_all(reply.as_bytes()).await.unwrap();
            };

            let (result, ()) = tokio::join!(client.call::<Value>("hello", ()), peer);

            if allowed {
                assert_eq!(result.unwrap(), true);
            } else {
                assert!(
                    matches!(
                        &result,
                        Err(ConnectionError::Frame(error))
                            if matches!(**error, FrameError::Codec(CodecError::InvalidMessage))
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
async fn cancellation_discards_late_replies_without_sending_plain_mode_extensions() {
    timeout(LIMIT, async {
        let (client, mut reader, mut writer) = pair(1024);
        assert!(matches!(
            client.call::<Value>("bad", json!(1)).await,
            Err(ConnectionError::Invalid(_))
        ));
        assert!(matches!(
            client.notify(&json!({"method": "kelson/ack"})).await,
            Err(ConnectionError::Unsupported)
        ));

        let old = tokio::select! {
            result = client.call::<Value>("abandon", ()) => panic!("{result:?}"),
            request = request(&mut reader) => request.0,
        };

        let peer = async {
            let (id, method) = request(&mut reader).await;
            assert_eq!(method, "next");
            assert_ne!(id, old);

            succeed(&mut writer, old, json!("late")).await;

            writer
                .send(&Message::Failure {
                    id,
                    error: ProtocolError::MethodNotFound.into(),
                })
                .await
                .unwrap();
        };

        let (result, ()) = tokio::join!(client.call::<Value>("next", ()), peer);

        let Err(ConnectionError::Remote(error)) = result else {
            panic!("expected a remote failure")
        };
        assert_eq!(error.propagate().code, -32601);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_closed_connection_reports_its_error_before_validation() {
    timeout(LIMIT, async {
        let (client, reader, writer) = pair(1024);
        drop((reader, writer));
        assert!(matches!(
            client.call::<Value>("read", ()).await,
            Err(ConnectionError::Closed)
        ));

        let invalid = json!(false);
        let unserializable = BTreeMap::from([((1, 2), 3)]);
        for result in [
            client.call::<Value>("bad", &invalid).await.map(drop),
            client.notify(&call_of("bad", invalid)).await,
            client.call::<Value>("bad", &unserializable).await.map(drop),
            client.call_stream("bad", &unserializable).await.map(drop),
            client.respond(Id::Null, Ok(&unserializable)).await,
        ] {
            assert!(matches!(result, Err(ConnectionError::Closed)), "{result:?}");
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_send_completes_only_after_the_line_is_written() {
    timeout(LIMIT, async {
        // The pipe holds 64 bytes, so the send waits for the peer to read.
        let (client, mut reader, _writer) = pair(64);
        let bulk = call_of("bulk", json!(["x".repeat(1024)]));
        let mut sent = pin!(client.notify(&bulk));
        assert!(
            timeout(Duration::from_millis(50), sent.as_mut())
                .await
                .is_err()
        );
        let (result, received) = tokio::join!(sent, reader.recv());
        result.unwrap();
        assert!(matches!(
            received.unwrap(),
            Some(Message::Notification { method, .. }) if method == "bulk"
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn dropping_the_client_interrupts_a_blocked_write() {
    timeout(LIMIT, async {
        // The peer's writer stays open, or its end of file would stop the driver by itself.
        let (reader, _tx) = io::duplex(64);
        let (mut rx, writer) = io::duplex(64);
        let client = Connection::from_io(reader, writer).unwrap();
        {
            let bulk = call_of("bulk", json!(["x".repeat(1024)]));
            let mut sent = pin!(client.notify(&bulk));
            // A single byte confirms the write has started and leaves the line blocked.
            let mut first_byte = [0];
            tokio::select! {
                result = &mut sent => panic!("{result:?}"),
                read = rx.read_exact(&mut first_byte) => { read.unwrap(); }
            }
        }

        drop(client);

        let mut rest = Vec::new();
        rx.read_to_end(&mut rest).await.unwrap();
        assert!(!rest.ends_with(b"\n"), "the blocked line was written out");
    })
    .await
    .unwrap();
}
