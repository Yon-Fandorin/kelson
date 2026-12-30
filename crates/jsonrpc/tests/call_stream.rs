//! What a call stream gets before the reply, with and without the extensions.

#![cfg(test)]

use std::{
    io::{self as std_io, Write},
    num::NonZeroUsize,
    pin::pin,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use futures_util::FutureExt;
use kelson_jsonrpc::{
    CallStream, Connection, ConnectionBuilder, ConnectionError, Id, Incoming, Line, Message,
    NdjsonReader, NdjsonWriter, ProtocolError, RawJson, TryRecvError, decode, extension,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{self, DuplexStream},
    time::timeout,
};
use tracing::{Level, subscriber::set_global_default};

const LIMIT: Duration = Duration::from_secs(5);

const QUEUE_CAPACITY: usize = 2;

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "method", content = "params")]
enum Update {
    #[serde(rename = "kelson/progress")]
    Progress { item: u64 },
}

#[test]
fn a_call_stream_is_static_and_thread_safe() {
    fn check<T: Send + Sync + Unpin + 'static>() {}

    check::<CallStream>();
}

#[tokio::test]
async fn a_plain_stream_gets_what_arrives_before_the_reply_and_recv_gets_what_follows() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair();
        let params = json!({"sessionId": "s"});
        let mut stream = client.call_stream("session/prompt", &params).await.unwrap();
        let id = peer.called("session/prompt").await;
        assert_eq!(stream.id(), &id);

        let agent = async {
            peer.notify("session/update", 1).await;
            peer.ask(7, "session/request_permission").await;
            // The agent goes on only once it has its answer.
            assert_eq!(peer.next().await, success(7, json!("allow")));
            peer.notify("session/update", 2).await;
            peer.reply(id, json!("end_turn")).await;
            peer.notify("session/update", 3).await;
        };

        let turn = async {
            let mut messages = Vec::new();
            while let Some(message) = stream.recv().await.unwrap() {
                if let Incoming::Request { id, .. } = &message {
                    client.respond(id.clone(), Ok("allow")).await.unwrap();
                }

                messages.push(message);
            }

            assert_eq!(
                messages,
                [
                    note("session/update", 1),
                    ask(7, "session/request_permission"),
                    note("session/update", 2),
                ]
            );
            assert!(stream.recv().await.unwrap().is_none());
            assert_eq!(stream.reply::<String>().unwrap(), "end_turn");
        };

        // A receiver that already waits gets only what follows the reply.
        let (received, (), ()) = tokio::join!(client.recv(), agent, turn);

        assert_eq!(received.unwrap(), note("session/update", 3));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_kelson_stream_gets_its_progress_and_recv_gets_the_rest() {
    timeout(LIMIT, async {
        let (client, mut peer) = negotiated_pair().await;
        let mut stream = client.call_stream("agent.prompt", ()).await.unwrap();
        let id = peer.called("agent.prompt").await;
        let other = Id::String("999".into());

        let agent = async {
            peer.send(progress(&id, 1)).await;
            peer.ask(7, "confirm").await;
            // The peer goes on only once it has its answer.
            assert_eq!(peer.next().await, success(7, json!(true)));
            peer.send(progress(&other, 9)).await;
            peer.send(progress(&id, 2)).await;
            peer.reply(id.clone(), json!("done")).await;
            peer.notify("after", 3).await;
        };

        let reading = async {
            let mut items = Vec::new();
            while let Some(message) = stream.recv().await.unwrap() {
                items.push(message.parse::<Update>().unwrap());
            }

            let expected = [1, 2].map(|item| Some(Update::Progress { item }));
            assert_eq!(items, expected);
            assert_eq!(stream.reply::<String>().unwrap(), "done");
        };

        let receiving = async {
            assert_eq!(client.recv().await.unwrap(), ask(7, "confirm"));
            client
                .respond(Id::Number(7.into()), Ok(true))
                .await
                .unwrap();
            assert_eq!(client.recv().await.unwrap(), note("after", 3));
        };

        tokio::join!(agent, reading, receiving);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_late_reader_gets_the_messages_in_order_and_none_from_after_the_reply() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair();
        let mut stream = client.call_stream("prompt", ()).await.unwrap();
        let id = peer.called("prompt").await;
        assert!(matches!(stream.try_recv(), Err(TryRecvError::Empty)));

        peer.notify("update", 1).await;
        peer.notify("update", 2).await;
        peer.reply(id, json!("done")).await;
        peer.notify("update", 3).await;
        settle(&client, &mut peer).await;

        assert_eq!(stream.try_recv().unwrap(), Some(note("update", 1)));
        assert_eq!(stream.recv().await.unwrap(), Some(note("update", 2)));
        assert_eq!(stream.try_recv().unwrap(), None);
        assert_eq!(stream.reply::<String>().unwrap(), "done");
        assert_eq!(stream.recv().await.unwrap(), None);
        assert_eq!(client.recv().await.unwrap(), note("update", 3));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_message_that_arrived_before_the_call_stays_with_recv() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair();
        peer.notify("update", 0).await;
        settle(&client, &mut peer).await;

        let mut stream = client.call_stream("prompt", ()).await.unwrap();
        let id = peer.called("prompt").await;
        peer.notify("update", 1).await;
        peer.reply(id, json!("done")).await;

        assert_eq!(stream.recv().await.unwrap(), Some(note("update", 1)));
        assert_eq!(stream.recv().await.unwrap(), None);
        assert_eq!(client.recv().await.unwrap(), note("update", 0));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_queued_plain_stream_leaves_peer_requests_to_recv() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair();
        // The notification cannot fit in the pipe until the peer starts reading.
        let bulk = json!({"method": "bulk", "params": ["x".repeat(8192)]});
        let mut blocked = pin!(client.notify(&bulk));
        assert!(blocked.as_mut().now_or_never().is_none());
        let mut stream = client.call_stream("prompt", ()).await.unwrap();
        assert!(matches!(
            client.call_stream("another", ()).await,
            Err(ConnectionError::AlreadyStreaming)
        ));

        peer.ask(7, "confirm").await;
        tokio::select! {
            message = client.recv() => assert_eq!(message.unwrap(), ask(7, "confirm")),
            message = stream.recv() => panic!("the queued call took {message:?}"),
        }

        assert!(matches!(peer.next().await, Message::Notification { .. }));
        blocked.await.unwrap();
        let id = peer.called("prompt").await;
        peer.notify("update", 1).await;
        peer.reply(id, json!("done")).await;
        assert_eq!(stream.recv().await.unwrap(), Some(note("update", 1)));
        assert_eq!(stream.recv().await.unwrap(), None);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_cancelled_recv_loses_nothing() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair();
        let mut stream = client.call_stream("prompt", ()).await.unwrap();
        let id = peer.called("prompt").await;
        // Each of these futures waits and is then dropped.
        assert!(stream.recv().now_or_never().is_none());
        peer.notify("update", 1).await;
        settle(&client, &mut peer).await;
        assert_eq!(stream.recv().await.unwrap(), Some(note("update", 1)));
        assert!(stream.recv().now_or_never().is_none());
        peer.reply(id, json!("done")).await;

        assert_eq!(stream.recv().await.unwrap(), None);
        assert_eq!(stream.reply::<String>().unwrap(), "done");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_refusal_comes_from_reply() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair();
        let mut stream = client.call_stream("prompt", ()).await.unwrap();
        let id = peer.called("prompt").await;
        peer.notify("update", 1).await;
        let error = ProtocolError::InvalidParams.into();
        peer.send(Message::Failure { id, error }).await;
        settle(&client, &mut peer).await;

        assert_eq!(stream.recv().await.unwrap(), Some(note("update", 1)));
        assert_eq!(stream.try_recv().unwrap(), None);
        for _ in 0..2 {
            let Err(ConnectionError::Remote(remote)) = stream.reply::<Value>() else {
                panic!("expected the refusal of the peer");
            };

            assert_eq!(remote.propagate().code, -32602);
        }

        assert_eq!(stream.recv().await.unwrap(), None);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_reply_before_the_end_of_the_stream_is_refused() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair();
        let mut stream = client.call_stream("prompt", ()).await.unwrap();
        let id = peer.called("prompt").await;
        let early = stream.reply::<Value>();
        assert!(
            matches!(early, Err(ConnectionError::StreamNotEnded)),
            "{early:?}"
        );

        // The reply has arrived, but the stream has not been read to its end.
        peer.notify("update", 1).await;
        peer.reply(id, json!("done")).await;
        settle(&client, &mut peer).await;
        for _ in 0..2 {
            let early = stream.reply::<Value>();
            assert!(
                matches!(early, Err(ConnectionError::StreamNotEnded)),
                "{early:?}"
            );
            stream.recv().await.unwrap();
        }

        let mismatch = stream.reply::<u64>();
        assert!(
            matches!(mismatch, Err(ConnectionError::Protocol)),
            "{mismatch:?}"
        );
        assert_eq!(stream.reply::<String>().unwrap(), "done");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_lost_connection_ends_the_stream_after_what_had_arrived() {
    timeout(LIMIT, async {
        for client_dropped in [false, true] {
            let (client, mut peer) = pair();
            let mut stream = client.call_stream("prompt", ()).await.unwrap();
            peer.called("prompt").await;
            peer.notify("update", 1).await;
            settle(&client, &mut peer).await;
            // Each of the two ends the connection. The other one stays until the end.
            let _held = if client_dropped {
                drop(client);

                (None, Some(peer))
            } else {
                drop(peer);

                (Some(client), None)
            };

            assert_eq!(stream.recv().await.unwrap(), Some(note("update", 1)));
            let lost = stream.recv().await;
            assert!(matches!(lost, Err(ConnectionError::Closed)), "{lost:?}");
            assert!(matches!(
                stream.try_recv(),
                Err(TryRecvError::Connection(ConnectionError::Closed))
            ));
            let lost = stream.reply::<Value>();
            assert!(matches!(lost, Err(ConnectionError::Closed)), "{lost:?}");
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn only_one_plain_stream_can_be_open() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair();
        let _first = client.call_stream("first", ()).await.unwrap();
        let id = peer.called("first").await;
        let refused = client.call_stream("second", ()).await;
        assert!(
            matches!(refused, Err(ConnectionError::AlreadyStreaming)),
            "{refused:?}"
        );
        // A call still runs beside the stream, and the refused stream has sent nothing.
        settle(&client, &mut peer).await;

        // The reply frees the connection, also before anyone reads it.
        peer.reply(id, json!(1)).await;
        settle(&client, &mut peer).await;
        let second = client.call_stream("second", ()).await.unwrap();
        peer.called("second").await;

        // A drop frees it as well.
        drop(second);
        let _third = client.call_stream("third", ()).await.unwrap();
        peer.called("third").await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_negotiated_connection_reads_several_streams_apart() {
    timeout(LIMIT, async {
        let (client, mut peer) = negotiated_pair().await;
        let mut first = client.call_stream("first", ()).await.unwrap();
        let first_id = peer.called("first").await;
        let mut second = client.call_stream("second", ()).await.unwrap();
        let second_id = peer.called("second").await;
        assert_eq!(first.id(), &first_id);
        assert_eq!(second.id(), &second_id);

        peer.send(progress(&second_id, 2)).await;
        peer.send(progress(&first_id, 1)).await;
        peer.reply(second_id, json!("b")).await;
        peer.reply(first_id, json!("a")).await;

        for (stream, item, reply) in [(&mut first, 1, "a"), (&mut second, 2, "b")] {
            let message = stream.recv().await.unwrap().unwrap();
            assert_eq!(message.parse().unwrap(), Some(Update::Progress { item }));
            assert_eq!(stream.recv().await.unwrap(), None);
            assert_eq!(stream.reply::<String>().unwrap(), reply);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn dropping_a_kelson_stream_cancels_its_call() {
    timeout(LIMIT, async {
        let (record, sent) = mpsc::channel();
        let builder = Connection::builder().inspect_lines(move |line| {
            if let Line::Sent(bytes) = line {
                record.send(decode(bytes).unwrap()).unwrap();
            }
        });

        let (client, mut peer) = negotiated_pair_with(builder).await;
        let stream = client.call_stream("prompt", ()).await.unwrap();
        let id = peer.called("prompt").await;
        peer.send(progress(&id, 1)).await;
        settle(&client, &mut peer).await;
        drop(stream);

        assert_eq!(peer.next().await, cancellation(&id));
        assert_eq!(sent.try_iter().last(), Some(cancellation(&id)));
        // What the peer still sends for the call is ignored.
        peer.send(progress(&id, 2)).await;
        peer.reply(id, json!("late")).await;
        settle(&client, &mut peer).await;

        // A call that has its reply needs no cancellation.
        let stream = client.call_stream("prompt", ()).await.unwrap();
        let id = peer.called("prompt").await;
        peer.reply(id, json!("done")).await;
        settle(&client, &mut peer).await;
        drop(stream);
        settle(&client, &mut peer).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn dropping_a_plain_stream_answers_the_requests_that_were_not_read() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair();
        let stream = client.call_stream("prompt", ()).await.unwrap();
        let id = peer.called("prompt").await;
        peer.ask(7, "session/request_permission").await;
        peer.notify("update", 1).await;
        settle(&client, &mut peer).await;
        drop(stream);

        let Message::Failure { id: refused, error } = peer.next().await else {
            panic!("expected an answer to the unread request");
        };

        assert_eq!(refused, Id::Number(7.into()));
        assert_eq!(error.code, 1);
        // Nothing asks this peer to cancel, and what follows the drop is for `recv`.
        settle(&client, &mut peer).await;
        peer.reply(id, json!("late")).await;
        peer.notify("update", 2).await;
        assert_eq!(client.recv().await.unwrap(), note("update", 2));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn every_unread_request_of_a_dropped_stream_is_answered() {
    // More than the client's own messages that can wait for the transport.
    const REQUESTS: u64 = 300;

    timeout(LIMIT, async {
        let (client, mut peer) = pair();
        let stream = client.call_stream("prompt", ()).await.unwrap();
        peer.called("prompt").await;
        for id in 0..REQUESTS {
            peer.ask(id, "confirm").await;
        }

        settle(&client, &mut peer).await;
        drop(stream);

        for id in 0..REQUESTS {
            let Message::Failure { id: refused, error } = peer.next().await else {
                panic!("expected an answer to unread request {id}");
            };

            assert_eq!(refused, Id::Number(id.into()));
            assert_eq!(error.code, 1);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn an_overflowed_plain_stream_leaves_what_follows_to_recv_and_the_next_stream() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair_with(small_queues());
        let mut stream = client.call_stream("prompt", ()).await.unwrap();
        let first = peer.called("prompt").await;
        for n in 1..=3 {
            peer.notify("update", n).await;
        }

        peer.ask(7, "confirm").await;
        assert_eq!(client.recv().await.unwrap(), ask(7, "confirm"));
        assert_eq!(stream.recv().await.unwrap(), Some(note("update", 1)));
        assert_eq!(stream.recv().await.unwrap(), Some(note("update", 2)));
        let gap = stream.recv().await;
        assert!(
            matches!(gap, Err(ConnectionError::StreamOverflow)),
            "{gap:?}"
        );

        let mut next = client.call_stream("prompt", ()).await.unwrap();
        let second = peer.called("prompt").await;
        peer.notify("update", 4).await;
        peer.reply(first, json!("late")).await;
        peer.reply(second, json!("done")).await;
        assert_eq!(next.recv().await.unwrap(), Some(note("update", 4)));
        assert_eq!(next.recv().await.unwrap(), None);
        assert_eq!(next.reply::<String>().unwrap(), "done");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_stream_opened_before_the_negotiation_keeps_taking_messages() {
    timeout(LIMIT, async {
        let (mut client, mut peer) = pair();
        let mut stream = client.call_stream("prompt", ()).await.unwrap();
        let prompt = peer.called("prompt").await;
        let accept = async {
            let id = peer.called(extension::INITIALIZE).await;
            peer.reply(id, extension::initialize()).await;
        };

        let (result, ()) = tokio::join!(client.initialize(extension::initialize()), accept);
        result.unwrap();

        peer.ask(7, "confirm").await;
        peer.reply(prompt, json!("done")).await;
        peer.ask(8, "confirm").await;
        assert_eq!(stream.recv().await.unwrap(), Some(ask(7, "confirm")));
        assert_eq!(stream.recv().await.unwrap(), None);
        assert_eq!(client.recv().await.unwrap(), ask(8, "confirm"));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_stream_obeys_the_limits_of_a_call() {
    timeout(LIMIT, async {
        let one = NonZeroUsize::new(1).unwrap();
        let (client, mut peer) = pair_with(Connection::builder().max_concurrent_requests(one));

        let reserved = client.call_stream("kelson/ping", ()).await;
        assert!(
            matches!(reserved, Err(ConnectionError::Unsupported)),
            "{reserved:?}"
        );

        let call = client.call::<Value>("wait", ());
        let stream = async {
            let id = peer.called("wait").await;
            let busy = client.call_stream("prompt", ()).await;
            assert!(matches!(busy, Err(ConnectionError::Busy)), "{busy:?}");
            peer.reply(id, Value::Null).await;
        };

        let (result, ()) = tokio::join!(call, stream);
        result.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_request_that_finds_no_room_in_a_plain_stream_is_refused() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair_with(small_queues());
        let mut stream = client.call_stream("prompt", ()).await.unwrap();
        let id = peer.called("prompt").await;
        peer.notify("update", 1).await;
        peer.notify("update", 2).await;
        peer.ask(7, "confirm").await;

        let Message::Failure { id: refused, error } = peer.next().await else {
            panic!("expected a refusal");
        };

        assert_eq!(refused, Id::Number(7.into()));
        assert_eq!(error.code, 8);
        // The stream goes on.
        peer.reply(id, json!("done")).await;
        assert_eq!(stream.recv().await.unwrap(), Some(note("update", 1)));
        assert_eq!(stream.recv().await.unwrap(), Some(note("update", 2)));
        assert_eq!(stream.recv().await.unwrap(), None);
        assert_eq!(stream.reply::<String>().unwrap(), "done");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_notification_that_finds_no_room_in_a_plain_stream_fails_only_its_call() {
    timeout(LIMIT, async {
        let (client, mut peer) = pair_with(small_queues());
        let mut stream = client.call_stream("prompt", ()).await.unwrap();
        let id = peer.called("prompt").await;
        for n in 1..=3 {
            peer.notify("update", n).await;
        }

        // The connection stays open, and the peer is not sent a cancellation.
        settle(&client, &mut peer).await;

        assert_eq!(stream.recv().await.unwrap(), Some(note("update", 1)));
        assert_eq!(stream.try_recv().unwrap(), Some(note("update", 2)));
        assert!(matches!(
            stream.try_recv(),
            Err(TryRecvError::Connection(ConnectionError::StreamOverflow))
        ));
        let gap = stream.reply::<Value>();
        assert!(
            matches!(gap, Err(ConnectionError::StreamOverflow)),
            "{gap:?}"
        );
        let gap = stream.recv().await;
        assert!(
            matches!(gap, Err(ConnectionError::StreamOverflow)),
            "{gap:?}"
        );

        // What the peer sends from then on is for `recv`.
        peer.reply(id, json!("late")).await;
        peer.notify("update", 4).await;
        assert_eq!(client.recv().await.unwrap(), note("update", 4));
        let _next = client.call_stream("next", ()).await.unwrap();
        peer.called("next").await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_progress_overflow_fails_only_its_call() {
    timeout(LIMIT, async {
        let (client, mut peer) = negotiated_pair_with(small_queues()).await;
        let mut stream = client.call_stream("stream", ()).await.unwrap();
        let id = peer.called("stream").await;
        for item in 1..=3 {
            peer.send(progress(&id, item)).await;
        }

        // The peer is asked to stop.
        assert_eq!(peer.next().await, cancellation(&id));
        for item in 1..=2 {
            let message = stream.recv().await.unwrap().unwrap();
            assert_eq!(message.parse().unwrap(), Some(Update::Progress { item }));
        }

        let gap = stream.recv().await;
        assert!(
            matches!(gap, Err(ConnectionError::StreamOverflow)),
            "{gap:?}"
        );
        // The connection is still open, so another one would not help.
        assert!(!gap.unwrap_err().is_transient());

        // What the peer still sends for the call is ignored.
        peer.send(progress(&id, 4)).await;
        peer.reply(id, json!("late")).await;
        settle(&client, &mut peer).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn the_content_of_a_stream_stays_out_of_logs_debug_output_and_errors() {
    // The subscriber is the global one. With a subscriber for this thread only, another test that
    // reaches a log statement first can leave that statement off.
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    set_global_default(subscriber).unwrap();

    timeout(LIMIT, async {
        let secret = || Some(raw(json!({"text": "secret"})));
        let update = || Message::Notification {
            method: "update".into(),
            params: secret(),
        };

        // No other test uses this name, so its log line comes from here.
        let confirm = |id: u64| Message::Request {
            id: Id::Number(id.into()),
            method: "confirm/logged".into(),
            params: secret(),
        };

        let (client, mut peer) = pair_with(small_queues());
        let mut stream = client.call_stream("prompt", ()).await.unwrap();
        let id = peer.called("prompt").await;
        peer.send(update()).await;
        peer.send(update()).await;
        // Neither the ID nor the result of an unmatched reply belongs in the log.
        peer.reply(Id::String("secret".into()), json!("secret"))
            .await;
        // The stream has no room for this request, so it is refused.
        peer.send(confirm(7)).await;
        assert!(matches!(peer.next().await, Message::Failure { .. }));
        peer.reply(id, json!("secret")).await;

        let early = stream.reply::<Value>().unwrap_err();
        let mut shown = format!("{stream:?} {early} {early:?}");
        while let Some(message) = stream.recv().await.unwrap() {
            shown += &format!(" {message:?}");
        }

        let mismatch = stream.reply::<u64>().unwrap_err();
        shown += &format!(" {stream:?} {mismatch} {mismatch:?}");

        // A drop answers the request that was not read.
        let unread = client.call_stream("prompt", ()).await.unwrap();
        peer.called("prompt").await;
        peer.send(confirm(8)).await;
        settle(&client, &mut peer).await;
        drop(unread);
        assert!(matches!(peer.next().await, Message::Failure { .. }));

        assert!(!shown.contains("secret"), "{shown}");
    })
    .await
    .unwrap();

    let logged = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    // The refusal is logged with the method, so the subscriber was at work.
    assert!(logged.contains("confirm/logged"), "{logged}");
    assert!(
        logged.contains("ignored a reply with no matching call"),
        "{logged}"
    );
    assert!(!logged.contains("secret"), "{logged}");
}

#[tokio::test]
async fn a_progress_notification_that_is_not_one_ends_the_connection() {
    timeout(LIMIT, async {
        // A notification without an item, and the params of one written as an array.
        for malformed in [json!({"id": "2"}), json!(["2", 1])] {
            let (client, mut peer) = negotiated_pair().await;
            let mut stream = client.call_stream("stream", ()).await.unwrap();
            assert_eq!(peer.called("stream").await, Id::String("2".into()));
            peer.send(Message::Notification {
                method: extension::PROGRESS.into(),
                params: Some(raw(malformed)),
            })
            .await;

            let refused = stream.recv().await;
            assert!(
                matches!(refused, Err(ConnectionError::Protocol)),
                "{refused:?}"
            );
        }
    })
    .await
    .unwrap();
}

fn pair() -> (Connection, Peer) {
    pair_with(Connection::builder())
}

fn pair_with(builder: ConnectionBuilder) -> (Connection, Peer) {
    let (reader, tx) = io::duplex(4096);
    let (rx, writer) = io::duplex(4096);
    let peer = Peer {
        reader: NdjsonReader::new(rx),
        writer: NdjsonWriter::new(tx),
    };

    (builder.build_from_io(reader, writer).unwrap(), peer)
}

async fn negotiated_pair() -> (Connection, Peer) {
    negotiated_pair_with(Connection::builder()).await
}

async fn negotiated_pair_with(builder: ConnectionBuilder) -> (Connection, Peer) {
    let (mut client, mut peer) = pair_with(builder);
    let accept = async {
        let id = peer.called(extension::INITIALIZE).await;
        peer.reply(id, extension::initialize()).await;
    };

    let (result, ()) = tokio::join!(client.initialize(extension::initialize()), accept);
    result.unwrap();

    (client, peer)
}

// Returns a builder whose inbound queues hold `QUEUE_CAPACITY` messages.
fn small_queues() -> ConnectionBuilder {
    Connection::builder().receive_buffer_capacity(NonZeroUsize::new(QUEUE_CAPACITY).unwrap())
}

// Returns once the client has routed all that the peer has sent. The next message that the peer
// reads is the request of this call, so it also shows that the client has sent nothing else.
async fn settle(client: &Connection, peer: &mut Peer) {
    let answer = async {
        let id = peer.called("probe").await;
        peer.reply(id, Value::Null).await;
    };

    let (result, ()) = tokio::join!(client.call::<Value>("probe", ()), answer);
    result.unwrap();
}

// Returns the content of a message that holds `value`.
fn raw(value: Value) -> RawJson {
    RawJson::new(&value).unwrap()
}

// Returns a peer notification that carries `n`.
fn note(method: &str, n: u64) -> Incoming {
    Incoming::Notification {
        method: method.into(),
        params: Some(raw(json!({"n": n}))),
    }
}

// Returns a request from the peer.
fn ask(id: u64, method: &str) -> Incoming {
    Incoming::Request {
        id: Id::Number(id.into()),
        method: method.into(),
        params: None,
    }
}

// Returns the client's answer to a request from the peer.
fn success(id: u64, result: Value) -> Message {
    Message::Success {
        id: Id::Number(id.into()),
        result: raw(result),
    }
}

fn progress(id: &Id, item: u64) -> Message {
    extension::progress(id, item).unwrap()
}

fn cancellation(id: &Id) -> Message {
    Message::Notification {
        method: extension::CANCEL.into(),
        params: Some(raw(json!({"id": id}))),
    }
}

// Collects what a subscriber writes.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std_io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);

        Ok(bytes.len())
    }

    fn flush(&mut self) -> std_io::Result<()> {
        Ok(())
    }
}

struct Peer {
    reader: NdjsonReader<DuplexStream>,
    writer: NdjsonWriter<DuplexStream>,
}

impl Peer {
    // Returns the ID of the request that the client sent next, which must call `method`.
    async fn called(&mut self, method: &str) -> Id {
        match self.next().await {
            Message::Request {
                id, method: sent, ..
            } if sent == method => id,
            other => panic!("expected a request for {method}, got {other:?}"),
        }
    }

    async fn next(&mut self) -> Message {
        self.reader.recv().await.unwrap().unwrap()
    }

    async fn notify(&mut self, method: &str, n: u64) {
        let call = json!({"method": method, "params": {"n": n}});
        self.send(Message::notification(&call).unwrap()).await;
    }

    async fn ask(&mut self, id: u64, method: &str) {
        let call = json!({"method": method});
        self.send(Message::request(Id::Number(id.into()), &call).unwrap())
            .await;
    }

    async fn reply(&mut self, id: Id, result: Value) {
        let result = raw(result);
        self.send(Message::Success { id, result }).await;
    }

    async fn send(&mut self, message: Message) {
        self.writer.send(&message).await.unwrap();
    }
}
