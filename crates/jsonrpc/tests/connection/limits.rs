//! Tests the limits on pending calls, queue capacity and message size.

use std::{num::NonZeroUsize, sync::Arc};

use kelson_jsonrpc::{
    CodecError, Connection, ConnectionError, Id, Incoming, MAX_MESSAGE_SIZE, Message, MessageLimit,
    NdjsonWriter, encode,
};
use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt, time::timeout};

use super::support::{LIMIT, call_of, pair, pair_with, raw, request, succeed};

// The default of `ConnectionBuilder::max_concurrent_requests`.
const MAX_CALLS: usize = 256;

// Messages that wait for the transport before a sender waits for room.
const OUTGOING_CAPACITY: usize = 32;

#[tokio::test]
async fn cancelling_a_call_releases_capacity_for_the_next_request() {
    timeout(LIMIT, async {
        let (client, mut reader, mut writer) = pair(8192);
        let client = Arc::new(client);
        let mut tasks = Vec::new();
        for _ in 0..MAX_CALLS {
            let caller = client.clone();
            tasks.push(tokio::spawn(async move {
                caller.call::<Value>("wait", ()).await
            }));

            request(&mut reader).await;
        }

        assert!(matches!(
            client.call::<Value>("full", ()).await,
            Err(ConnectionError::Busy)
        ));
        let first = tasks.remove(0);
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());

        let reply = async {
            let (id, method) = request(&mut reader).await;
            assert_eq!(method, "next");

            succeed(&mut writer, id, json!(42)).await;
        };

        let (result, ()) = tokio::join!(client.call::<Value>("next", ()), reply);
        assert_eq!(result.unwrap(), 42);

        drop(writer);
        for task in tasks {
            assert!(matches!(task.await.unwrap(), Err(ConnectionError::Closed)));
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn the_builder_sets_how_many_calls_can_wait_for_a_reply() {
    timeout(LIMIT, async {
        let builder = Connection::builder().max_concurrent_requests(NonZeroUsize::MIN);
        let (client, mut reader, tx) = pair_with(builder, 1024);
        let mut writer = NdjsonWriter::new(tx);
        let peer = async {
            let (id, _) = request(&mut reader).await;
            let refused = client.call::<Value>("second", ()).await;
            assert!(matches!(refused, Err(ConnectionError::Busy)), "{refused:?}");

            succeed(&mut writer, id, json!(true)).await;
        };

        let (result, ()) = tokio::join!(client.call::<Value>("first", ()), peer);

        assert_eq!(result.unwrap(), true);
    })
    .await
    .unwrap();
}

// Tokio's channels panic above their own maximum.
#[tokio::test]
async fn the_largest_queue_and_call_limits_are_accepted() {
    timeout(LIMIT, async {
        let builder = Connection::builder()
            .receive_buffer_capacity(NonZeroUsize::MAX)
            .max_concurrent_requests(NonZeroUsize::MAX);
        let (client, mut reader, tx) = pair_with(builder, 1024);
        let mut writer = NdjsonWriter::new(tx);
        let peer = async {
            let (id, _) = request(&mut reader).await;
            succeed(&mut writer, id, json!(true)).await;
        };

        let (result, ()) = tokio::join!(client.call::<Value>("first", ()), peer);

        assert_eq!(result.unwrap(), true);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_configured_limit_rejects_oversized_outgoing_messages_and_keeps_the_connection() {
    timeout(LIMIT, async {
        let limit = MessageLimit::new(256).unwrap();
        let builder = Connection::builder().max_message_size(limit);
        let (client, mut peer_reader, mut peer_writer) = pair_with(builder, 4096);
        let large = json!(["x".repeat(300)]);

        for result in [
            client.call::<Value>("big", &large).await.map(drop),
            client.notify(&call_of("big", large.clone())).await,
            client
                .respond(Id::Number(9.into()), Ok(large.clone()))
                .await,
        ] {
            assert!(matches!(
                result,
                Err(ConnectionError::Invalid(CodecError::TooLarge))
            ));
        }

        let peer = async {
            let (id, method) = request(&mut peer_reader).await;
            assert_eq!(method, "small");
            let reply = Message::Success {
                id,
                result: raw(json!(true)),
            };
            let mut line = encode(&reply).unwrap().into_bytes();
            line.push(b'\n');
            // An incoming line over the limit ends the connection.
            line.extend([b' '; 300]);
            line.push(b'\n');
            peer_writer.write_all(&line).await.unwrap();
        };

        let (result, ()) = tokio::join!(client.call::<Value>("small", ()), peer);
        assert_eq!(result.unwrap(), true);
        let ended = client.recv().await;
        assert!(
            matches!(ended, Err(ConnectionError::MessageTooLarge)),
            "{ended:?}"
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn rejected_calls_release_their_queue_slot_before_registration() {
    timeout(LIMIT, async {
        let limit = MessageLimit::new(256).unwrap();
        let builder = Connection::builder().max_message_size(limit);
        let (client, mut peer_reader, tx) = pair_with(builder, 4096);
        let mut peer_writer = NdjsonWriter::new(tx);

        // A leaked slot would block the queue and a leaked registration would make the
        // client busy.
        let rejected = MAX_CALLS + OUTGOING_CAPACITY;
        let large = json!(["x".repeat(300)]);
        for _ in 0..rejected {
            assert!(matches!(
                client.call::<Value>("big", &large).await,
                Err(ConnectionError::Invalid(CodecError::TooLarge))
            ));
        }

        let peer = async {
            let (id, method) = request(&mut peer_reader).await;
            assert_eq!(method, "small");

            succeed(&mut peer_writer, id, json!(true)).await;
        };

        let (result, ()) = tokio::join!(client.call::<Value>("small", ()), peer);
        assert_eq!(result.unwrap(), true);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_raised_limit_allows_messages_over_the_default_in_both_directions() {
    timeout(LIMIT, async {
        let limit = MessageLimit::new(2 * MAX_MESSAGE_SIZE).unwrap();
        let builder = Connection::builder().max_message_size(limit);
        let (client, reader, tx) = pair_with(builder, 64 * 1024);
        let mut reader = reader.max_message_size(limit);
        let mut writer = NdjsonWriter::new(tx).max_message_size(limit);
        let params = json!(["x".repeat(MAX_MESSAGE_SIZE)]);
        let note = Message::Notification {
            method: "bulk".into(),
            params: Some(raw(params.clone())),
        };

        // Compare without printing the payload on failure.
        let bulk = call_of("bulk", params);
        let (sent, received) = tokio::join!(client.notify(&bulk), reader.recv());
        sent.unwrap();
        assert!(
            received.unwrap().as_ref() == Some(&note),
            "the peer's copy differs"
        );

        let (sent, received) = tokio::join!(writer.send(&note), client.recv());
        sent.unwrap();
        let Incoming::Notification { method, params } = received.unwrap() else {
            panic!("expected a notification");
        };
        let received = Message::Notification { method, params };
        assert!(received == note, "the client's copy differs");
    })
    .await
    .unwrap();
}
