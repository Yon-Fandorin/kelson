//! Tests NDJSON reads that wait for room in the receiver's queue.

use std::pin::pin;

use futures_util::poll;
use kelson_jsonrpc::{
    Connection, ConnectionBuilder, ConnectionError, Id, Line, Message, NdjsonReader, NdjsonWriter,
    extension,
};
use serde_json::{Value, json};
use tokio::{io, sync::mpsc, time::timeout};

use super::support::{
    LIMIT, PIPE_CAPACITY, call_of, capacity, incoming, note, raw, raw_peer, request,
};

#[tokio::test(start_paused = true)]
async fn a_full_queue_holds_up_later_replies_but_not_writes() {
    timeout(LIMIT, async {
        let (builder, mut lines) = waiting();
        let (client, mut reader, mut writer) = raw_peer(builder, PIPE_CAPACITY);
        let mut call = pin!(client.call::<bool>("probe", ()));
        assert!(poll!(&mut call).is_pending());
        let Some(Message::Request { id, .. }) = reader.recv().await.unwrap() else {
            panic!("expected the probe");
        };
        let ask = request(Id::Number(7.into()));
        for message in [
            note(1),
            note(2),
            ask.clone(),
            Message::Success {
                id,
                result: raw(json!(true)),
            },
        ] {
            writer.send(&message).await.unwrap();
        }

        for _ in 0..2 {
            lines.recv().await.unwrap();
        }

        client.notify(&call_of("note", json!([0]))).await.unwrap();
        assert_eq!(reader.recv().await.unwrap(), Some(note(0)));
        assert!(lines.is_empty());
        assert_eq!(client.recv().await.unwrap(), incoming(note(1)));
        lines.recv().await.unwrap();
        assert!(poll!(&mut call).is_pending());
        assert_eq!(client.recv().await.unwrap(), incoming(note(2)));
        assert!(call.await.unwrap());
        assert_eq!(client.recv().await.unwrap(), incoming(ask));
        client.respond(Id::Number(7.into()), Ok(42)).await.unwrap();
        assert!(matches!(
            reader.recv().await.unwrap(),
            Some(Message::Success { .. })
        ));
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn opening_a_stream_does_not_take_a_notification_already_waiting_for_room() {
    timeout(LIMIT, async {
        let (builder, mut lines) = waiting();
        let (client, mut reader, mut writer) = raw_peer(builder, PIPE_CAPACITY);
        for n in [1, 2] {
            writer.send(&note(n)).await.unwrap();
            lines.recv().await.unwrap();
        }

        let mut stream = client.call_stream("stream", ()).await.unwrap();
        let Some(Message::Request { id, .. }) = reader.recv().await.unwrap() else {
            panic!("expected the stream request");
        };
        assert_eq!(client.try_recv().unwrap(), incoming(note(1)));
        assert_eq!(client.recv().await.unwrap(), incoming(note(2)));
        for n in [3, 4] {
            writer.send(&note(n)).await.unwrap();
            lines.recv().await.unwrap();
        }

        writer
            .send(&Message::Success {
                id,
                result: raw(json!(42)),
            })
            .await
            .unwrap();
        assert_eq!(stream.try_recv().unwrap(), Some(incoming(note(3))));
        assert_eq!(stream.recv().await.unwrap(), Some(incoming(note(4))));
        assert!(stream.recv().await.unwrap().is_none());
        assert_eq!(stream.reply::<u32>().unwrap(), 42);
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn shutdown_and_drop_stop_a_reader_waiting_for_a_stream() {
    timeout(LIMIT, async {
        for shutdown in [true, false] {
            let (builder, mut lines) = waiting();
            let (client, mut reader, mut writer) = raw_peer(builder, PIPE_CAPACITY);
            let mut stream = client.call_stream("stream", ()).await.unwrap();
            reader.recv().await.unwrap().unwrap();
            for n in [1, 2] {
                writer.send(&note(n)).await.unwrap();
                lines.recv().await.unwrap();
            }

            if shutdown {
                client.shutdown().await.unwrap();
            } else {
                drop(client);
            }

            assert!(reader.recv().await.unwrap().is_none());
            assert_eq!(stream.recv().await.unwrap(), Some(incoming(note(1))));
            assert!(matches!(stream.recv().await, Err(ConnectionError::Closed)));
        }
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn dropping_a_full_plain_stream_redirects_the_waiting_request_before_eof() {
    timeout(LIMIT, async {
        let (builder, mut lines) = waiting();
        let (client, mut reader, mut writer) = raw_peer(builder, PIPE_CAPACITY);
        let stream = client.call_stream("stream", ()).await.unwrap();
        reader.recv().await.unwrap().unwrap();
        let ask = request(Id::Number(1.into()));
        for message in [note(1), ask.clone()] {
            writer.send(&message).await.unwrap();
            lines.recv().await.unwrap();
        }

        writer.send(&note(2)).await.unwrap();
        drop(writer);
        drop(stream);
        assert_eq!(client.recv().await.unwrap(), incoming(ask));
        assert_eq!(client.recv().await.unwrap(), incoming(note(2)));
        assert!(matches!(client.recv().await, Err(ConnectionError::Closed)));
        assert!(reader.recv().await.unwrap().is_none());
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_failed_write_stops_before_the_reply_after_a_waiting_notification() {
    timeout(LIMIT, async {
        let (builder, mut lines) = waiting();
        let (client, mut reader, mut writer) = raw_peer(builder, PIPE_CAPACITY);
        let mut call = pin!(client.call::<bool>("probe", ()));
        assert!(poll!(&mut call).is_pending());
        let Some(Message::Request { id, .. }) = reader.recv().await.unwrap() else {
            panic!("expected the probe");
        };
        // The reply is already buffered when the second notification needs room.
        for message in [
            note(1),
            note(2),
            note(3),
            Message::Success {
                id,
                result: raw(json!(true)),
            },
        ] {
            writer.send(&message).await.unwrap();
        }

        fail_write_while_waiting(&client, reader, &mut lines).await;
        assert!(matches!(call.await, Err(ConnectionError::Frame(_))));
        assert_eq!(client.recv().await.unwrap(), incoming(note(1)));
        assert!(matches!(
            client.recv().await,
            Err(ConnectionError::Frame(_))
        ));
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_failed_write_stops_at_the_first_event_that_needs_room() {
    timeout(LIMIT, async {
        let (builder, mut lines) = waiting();
        let (client, mut reader, mut writer) = raw_peer(builder, PIPE_CAPACITY);
        let mut reply = extension::initialize();
        reply["session_id"] = json!("saved");
        reply["subscribed"] = json!(true);
        let (subscription, ()) = tokio::join!(
            client.resume("saved", extension::initialize()),
            answer(&mut reader, &mut writer, reply),
        );
        let mut subscription = subscription.unwrap();
        lines.recv().await.unwrap();

        for n in 1..=4 {
            writer
                .send(&Message::Notification {
                    method: extension::EVENT.into(),
                    params: Some(raw(json!({"n": n}))),
                })
                .await
                .unwrap();
        }

        fail_write_while_waiting(&client, reader, &mut lines).await;
        assert_eq!(subscription.recv().await.unwrap(), json!({"n": 1}));
        assert!(matches!(
            subscription.recv().await,
            Err(ConnectionError::Frame(_))
        ));
        assert!(lines.is_empty(), "read past the second event");
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_failed_write_ends_a_blocked_plain_stream_before_its_reply() {
    timeout(LIMIT, interrupted_stream(false)).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_failed_write_ends_a_blocked_negotiated_stream_before_its_reply() {
    timeout(LIMIT, interrupted_stream(true)).await.unwrap();
}

// The driver runs on this thread, so once the test gets the signal it has also tried to
// queue the line. No receiver needs to start until the second line has reached a full queue.
fn waiting() -> (ConnectionBuilder, mpsc::UnboundedReceiver<()>) {
    let (seen, lines) = mpsc::unbounded_channel();
    let builder = Connection::builder()
        .wait_when_full()
        .receive_buffer_capacity(capacity(1))
        .inspect_lines(move |line| {
            if let Line::Received(_) = line {
                let _ = seen.send(());
            }
        });

    (builder, lines)
}

async fn interrupted_stream(negotiated: bool) {
    let (builder, mut lines) = waiting();
    let (mut client, mut reader, mut writer) = raw_peer(builder, PIPE_CAPACITY);
    if negotiated {
        let (result, ()) = tokio::join!(
            client.initialize(extension::initialize()),
            answer(&mut reader, &mut writer, extension::initialize()),
        );
        result.unwrap();
        lines.recv().await.unwrap();
    }

    let mut stream = client.call_stream("stream", ()).await.unwrap();
    let Some(Message::Request { id, .. }) = reader.recv().await.unwrap() else {
        panic!("expected the stream request");
    };
    let item = |n| {
        if negotiated {
            extension::progress(&id, n).unwrap()
        } else {
            note(n)
        }
    };

    let first = item(1);
    for message in [
        first.clone(),
        item(2),
        Message::Success {
            id,
            result: raw(json!(true)),
        },
    ] {
        writer.send(&message).await.unwrap();
    }

    fail_write_while_waiting(&client, reader, &mut lines).await;
    assert_eq!(stream.recv().await.unwrap(), Some(incoming(first)));
    assert!(matches!(
        stream.recv().await,
        Err(ConnectionError::Frame(_))
    ));
    assert!(matches!(
        stream.reply::<bool>(),
        Err(ConnectionError::Frame(_))
    ));
}

async fn answer(
    reader: &mut NdjsonReader<io::DuplexStream>,
    writer: &mut NdjsonWriter<io::DuplexStream>,
    result: Value,
) {
    let Some(Message::Request { id, .. }) = reader.recv().await.unwrap() else {
        panic!("expected a request");
    };
    writer
        .send(&Message::Success {
            id,
            result: raw(result),
        })
        .await
        .unwrap();
}

async fn fail_write_while_waiting(
    client: &Connection,
    reader: NdjsonReader<io::DuplexStream>,
    lines: &mut mpsc::UnboundedReceiver<()>,
) {
    for _ in 0..2 {
        lines.recv().await.unwrap();
    }

    drop(reader);
    let result = client.notify(&call_of("broken", json!([]))).await;
    assert!(matches!(result, Err(ConnectionError::Frame(_))));
}
