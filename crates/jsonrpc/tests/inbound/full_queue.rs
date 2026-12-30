//! Checks refusals, dropped notifications and overflow with the default queue policy.

use std::pin::pin;

use futures_util::future::{join, join_all};
#[cfg(feature = "websocket")]
use kelson_jsonrpc::websocket::{Connector, WebSocket};
use kelson_jsonrpc::{
    Connection, ConnectionError, Id, Incoming, Message, MessageLimit, TryRecvError,
    error::{CodedError, Kind},
    extension,
};
use serde_json::{Value, json};
#[cfg(feature = "websocket")]
use tokio::io;
use tokio::time::timeout;

use super::support::{
    LIMIT, PIPE_CAPACITY, barrier, call_of, capacity, connected_pairs, echo_method, incoming, jobs,
    note, raw, raw_peer, request,
};

// The refusals and cancellations that a client lets wait for its peer to read.
const ANSWER_CAPACITY: usize = 1024;

#[tokio::test]
async fn a_request_that_finds_the_queue_full_is_refused_and_the_connection_stays() {
    timeout(LIMIT, async {
        let builder = Connection::builder().receive_buffer_capacity(capacity(2));
        for (framing, caller, server) in connected_pairs(builder).await {
            let mut held = pin!(join(
                caller.call::<Value>("first", ()),
                caller.call::<Value>("second", ())
            ));
            let refused = tokio::select! {
                biased;
                replies = &mut held => panic!("{framing}: {replies:?}"),
                result = caller.call::<Value>("third", ()) => result,
            };

            let Err(ConnectionError::Remote(remote)) = refused else {
                panic!("{framing}: {refused:?}")
            };
            // gRPC's number for `RESOURCE_EXHAUSTED`, which a kelson caller may retry.
            assert_eq!(remote.peer_kind(), Kind::ResourceExhausted, "{framing}");
            assert_eq!(remote.kind(), Kind::Unavailable, "{framing}");
            let error = remote.propagate();
            assert_eq!(error.code, 8, "{framing}");
            assert_eq!(
                error.data,
                Some(json!({"code": "kelson.resource_exhausted"})),
                "{framing}"
            );

            let answer = async {
                for _ in 0..2 {
                    echo_method(&server).await;
                }
            };

            let ((first, second), ()) = tokio::join!(held, answer);
            assert_eq!(first.expect(framing), "first");
            assert_eq!(second.expect(framing), "second");

            let (result, ()) = tokio::join!(caller.call::<Value>("next", ()), echo_method(&server));
            assert_eq!(result.expect(framing), "next");
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_cancellation_that_finds_the_queue_full_is_dropped_and_the_connection_stays() {
    timeout(LIMIT, async {
        let builder = Connection::builder().receive_buffer_capacity(capacity(2));
        for (framing, mut caller, server) in connected_pairs(builder).await {
            negotiate(&mut caller, &server).await;
            {
                let mut abandoned = pin!(join_all(jobs(&caller, 2)));
                tokio::select! {
                    biased;
                    replies = &mut abandoned => panic!("{framing}: {replies:?}"),
                    () = barrier(&caller, &server) => {},
                }
            }

            // Dropping the two calls sent their cancellations, while the requests still fill the
            // queue.
            barrier(&caller, &server).await;

            echo_method(&server).await;
            echo_method(&server).await;
            let (result, ()) = tokio::join!(caller.call::<Value>("next", ()), echo_method(&server));
            assert_eq!(result.expect(framing), "next");
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_client_that_only_calls_survives_a_burst_of_notifications() {
    timeout(LIMIT, async {
        for (framing, client, peer) in connected_pairs(Connection::builder()).await {
            let flood = async {
                let Incoming::Request { id, .. } = peer.recv().await.unwrap() else {
                    panic!("expected a request")
                };
                for n in 0..33 {
                    peer.notify(&call_of("note", json!([n]))).await.unwrap();
                }

                // A closed connection shows as a failed call, so the reply is not checked.
                let _ = peer.respond(id, Ok(json!(true))).await;
            };

            let (result, ()) = tokio::join!(client.call::<Value>("wait", ()), flood);

            assert_eq!(result.expect(framing), json!(true));
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn notifications_past_the_queue_are_dropped_until_something_receives() {
    timeout(LIMIT, async {
        let builder = Connection::builder().receive_buffer_capacity(capacity(2));
        for (framing, peer, client) in connected_pairs(builder).await {
            for n in 0..3 {
                peer.notify(&call_of("note", json!([n]))).await.unwrap();
            }

            // The client has read all three once its own call returns.
            barrier(&peer, &client).await;

            for n in [0, 1] {
                assert_eq!(
                    client.recv().await.expect(framing),
                    incoming(note(n)),
                    "{framing}"
                );
            }

            // The third did not fit, so the next one that arrives follows the second.
            peer.notify(&call_of("note", json!([3]))).await.unwrap();
            assert_eq!(
                client.recv().await.expect(framing),
                incoming(note(3)),
                "{framing}"
            );
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_receiver_that_falls_behind_loses_the_connection_after_the_queued_notifications() {
    timeout(LIMIT, async {
        let builder = Connection::builder().receive_buffer_capacity(capacity(2));
        let (client, _reader, mut writer) = raw_peer(builder, 8192);

        // Once something receives, a gap has to show.
        writer.send(&note(0)).await.unwrap();
        assert_eq!(client.recv().await.unwrap(), incoming(note(0)));
        for seq in 1..=3 {
            writer.send(&note(seq)).await.unwrap();
        }

        let result = client.call::<Value>("wait", ()).await;
        assert!(
            matches!(result, Err(ConnectionError::Overflow)),
            "{result:?}"
        );
        for seq in 1..=2 {
            assert_eq!(client.recv().await.unwrap(), incoming(note(seq)));
        }

        assert!(matches!(
            client.recv().await,
            Err(ConnectionError::Overflow)
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn an_empty_try_recv_starts_reporting_overflow_after_the_queued_messages() {
    timeout(LIMIT, async {
        let builder = Connection::builder().receive_buffer_capacity(capacity(2));
        let (client, mut reader, mut writer) = raw_peer(builder, PIPE_CAPACITY);
        assert!(matches!(client.try_recv(), Err(TryRecvError::Empty)));
        for n in 1..=3 {
            writer.send(&note(n)).await.unwrap();
        }

        drop(writer);
        assert!(reader.recv().await.unwrap().is_none());

        assert_eq!(client.try_recv().unwrap(), incoming(note(1)));
        assert_eq!(client.recv().await.unwrap(), incoming(note(2)));
        assert!(matches!(
            client.try_recv(),
            Err(TryRecvError::Connection(ConnectionError::Overflow))
        ));
        assert!(matches!(
            client.recv().await,
            Err(ConnectionError::Overflow)
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_refusal_over_the_message_limit_is_left_out() {
    timeout(LIMIT, async {
        let limit = MessageLimit::new(256).unwrap();
        let builder = Connection::builder()
            .max_message_size(limit)
            .receive_buffer_capacity(capacity(1));
        let (client, mut reader, mut writer) = raw_peer(builder, PIPE_CAPACITY);
        // Each request fits the limit, and the refusal of the second would not.
        let id = Id::String("x".repeat(200));
        for _ in 0..2 {
            writer.send(&request(id.clone())).await.unwrap();
        }

        let answer = async {
            let Some(Message::Request { id, method, .. }) = reader.recv().await.unwrap() else {
                panic!("expected the client's own request first")
            };
            assert_eq!(method, "next");
            let reply = Message::Success {
                id,
                result: raw(json!(true)),
            };
            writer.send(&reply).await.unwrap();
        };

        let (result, ()) = tokio::join!(client.call::<Value>("next", ()), answer);

        assert_eq!(result.unwrap(), true);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_peer_that_reads_no_refusals_loses_the_connection() {
    timeout(LIMIT, async {
        let builder = Connection::builder().receive_buffer_capacity(capacity(1));
        // The peer never reads, and the small pipe soon holds the client's refusals back.
        let (client, _reader, mut writer) = raw_peer(builder, 64);
        // One request is queued, and more refusals follow than can wait.
        for n in 0..ANSWER_CAPACITY + 8 {
            let sent = writer.send(&request(Id::Number(n.into()))).await;
            // The client closes the pipe once it gives up.
            if sent.is_err() {
                break;
            }
        }

        let result = client.call::<Value>("probe", ()).await;
        assert!(
            matches!(result, Err(ConnectionError::Overflow)),
            "{result:?}"
        );
    })
    .await
    .unwrap();
}

#[cfg(feature = "websocket")]
#[tokio::test]
async fn a_websocket_peer_that_reads_no_refusals_loses_the_connection() {
    timeout(LIMIT, async {
        let (near, far) = io::duplex(64);
        let (client, server) = tokio::join!(
            Connector::default().connect_stream(near, "ws://localhost/"),
            WebSocket::accept(far, &[])
        );
        let client = Connection::builder()
            .wait_when_full()
            .receive_buffer_capacity(capacity(1))
            .build_from_websocket(client.unwrap())
            .unwrap();
        let mut server = server.unwrap();
        for n in 0..ANSWER_CAPACITY + 8 {
            let sent = server
                .send_text(kelson_jsonrpc::encode(&request(Id::Number(n.into()))).unwrap())
                .await;
            if sent.is_err() {
                break;
            }
        }

        let result = client.call::<Value>("probe", ()).await;
        assert!(
            matches!(result, Err(ConnectionError::Overflow)),
            "{result:?}"
        );
    })
    .await
    .unwrap();
}

// Negotiates extensions, so that `caller` sends cancellations. `server` has received from then on.
async fn negotiate(caller: &mut Connection, server: &Connection) {
    let accept = async {
        let Incoming::Request { id, .. } = server.recv().await.unwrap() else {
            panic!("expected a request")
        };
        server
            .respond(id, Ok(extension::initialize()))
            .await
            .unwrap();
    };

    let (result, ()) = tokio::join!(caller.initialize(extension::initialize()), accept);

    result.unwrap();
}
