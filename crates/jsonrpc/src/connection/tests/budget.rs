//! How the inbound queues of one connection share memory.

use std::{pin::pin, sync::Arc, time::Duration};

use serde_json::{Value, json};
use tokio::{sync::mpsc, time::timeout};

use super::support::{BUDGET, LIMIT, PIPE_CAPACITY, Peer, TEXT, connect_with, raw, start};
use crate::{
    ConnectionError, Id, Incoming, Line, Message,
    connection::{Limits, ReplyMode, Session, inspect::LineInspector},
    extension,
};

#[tokio::test(start_paused = true)]
async fn taking_a_request_makes_room_for_an_event_in_a_nonempty_queue() {
    timeout(LIMIT, async {
        let (connection, mut peer, mut lines) = waiting();
        let (_link, mut events) = connection.subscribe(false).unwrap();
        peer.request(1, TEXT).await;
        let event = json!({"text": "x".repeat(TEXT / 2)});
        for _ in 0..2 {
            peer.notify(extension::EVENT, event.clone()).await;
        }

        peer.request(2, 2 * BUDGET).await;
        for _ in 0..3 {
            lines.recv().await.unwrap();
        }

        assert_eq!(events.len(), 1);
        let Incoming::Request { id, .. } = connection.try_recv().unwrap() else {
            panic!("expected a request");
        };
        assert_eq!(id, Id::Number(1.into()));
        // The next line cannot arrive until both events fit. Even with that memory held,
        // an empty request queue takes the oversized request.
        lines.recv().await.unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(received(&connection).await, Id::Number(2.into()));
        for _ in 0..2 {
            assert_eq!(events.recv().await.unwrap().into_item(), event);
        }
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn dropping_one_stream_releases_memory_for_another_streams_progress() {
    timeout(LIMIT, async {
        let (connection, mut peer, mut lines) = waiting();
        let (a, mut unread) = connection.stream_channel();
        let mut dropped = connection
            .send_request("a", None, ReplyMode::Stream(a))
            .await
            .unwrap();
        let first = peer.called().await;
        let (b, progress) = connection.stream_channel();
        let kept = connection
            .send_request("b", None, ReplyMode::Stream(b))
            .await
            .unwrap();
        let second = peer.called().await;
        for id in [&first, &second, &second] {
            peer.progress(id).await;
            lines.recv().await.unwrap();
        }

        assert_eq!(progress.len(), 1);
        peer.reply(second).await;
        dropped.discard(&mut unread);
        kept.reply().await.unwrap();
        assert_eq!(progress.len(), 2);
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn closing_a_full_event_queue_does_not_wait_for_a_consumer() {
    timeout(LIMIT, async {
        let (connection, mut peer, mut lines) = waiting();
        let (_link, mut events) = connection.subscribe(false).unwrap();
        let large = json!({"text": "x".repeat(2 * BUDGET)});
        for _ in 0..2 {
            peer.notify(extension::EVENT, large.clone()).await;
            lines.recv().await.unwrap();
        }

        // An oversized event gave back no bytes, but its queue is empty again.
        assert_eq!(events.recv().await.unwrap().into_item(), large);
        peer.notify(extension::EVENT, large).await;
        lines.recv().await.unwrap();
        events.close();
        peer.request(1, 0).await;
        assert_eq!(received(&connection).await, Id::Number(1.into()));
        assert_eq!(events.len(), 1);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_request_gets_room_only_after_one_is_taken() {
    timeout(LIMIT, async {
        let (connection, mut peer) = connect(BUDGET);
        for id in [1, 2, 3] {
            peer.request(id, TEXT).await;
        }

        assert_eq!(peer.refused().await, Id::Number(3.into()));

        assert_eq!(received(&connection).await, Id::Number(1.into()));
        for id in [4, 5] {
            peer.request(id, TEXT).await;
        }

        // The fourth took the room of the first, so the next refusal is for the fifth.
        assert_eq!(peer.refused().await, Id::Number(5.into()));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn an_empty_queue_takes_a_request_over_the_budget() {
    timeout(LIMIT, async {
        let (connection, mut peer) = connect(BUDGET);
        for id in [1, 2] {
            peer.request(id, 2 * BUDGET).await;
        }

        assert_eq!(peer.refused().await, Id::Number(2.into()));

        assert_eq!(received(&connection).await, Id::Number(1.into()));
        peer.request(3, 2 * BUDGET).await;
        assert_eq!(received(&connection).await, Id::Number(3.into()));
    })
    .await
    .unwrap();
}

// Params wait as text, so maps that would take a hundred times as much once parsed count as no
// more than their length.
#[tokio::test]
async fn a_request_counts_as_the_text_that_waits() {
    timeout(LIMIT, async {
        let (connection, mut peer) = connect(BUDGET);
        let params = Value::Array(vec![json!({"": 0}); 50]);
        for id in [1, 2, 3, 4] {
            peer.send(Message::Request {
                id: Id::Number(id.into()),
                method: "a".into(),
                params: Some(raw(params.clone())),
            })
            .await;
        }

        for id in [1, 2, 3, 4] {
            assert_eq!(received(&connection).await, Id::Number(id.into()));
        }
    })
    .await
    .unwrap();
}

// An event waits as a parsed value, and a map takes far more memory than its text.
#[tokio::test]
async fn an_event_counts_as_the_value_that_waits() {
    timeout(LIMIT, async {
        let (connection, mut peer) = connect(BUDGET);
        connection.enable_extensions();
        let (_link, mut events) = connection.subscribe(false).unwrap();
        // The three texts are short, and the maps of their values go over the budget.
        for _ in 0..3 {
            peer.notify(extension::EVENT, json!({"a": {"": 0}})).await;
        }

        let result = connection.request("probe", None, ReplyMode::Call).await;
        assert!(
            matches!(result, Err(ConnectionError::Overflow)),
            "{result:?}"
        );
        for _ in 0..2 {
            assert!(events.recv().await.is_some());
        }

        assert!(events.recv().await.is_none());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn events_count_against_the_same_budget_as_requests() {
    timeout(LIMIT, async {
        let (connection, mut peer) = connect(BUDGET);
        connection.enable_extensions();
        let (_link, mut events) = connection.subscribe(false).unwrap();
        for id in [1, 2] {
            peer.request(id, TEXT).await;
        }

        // The event queue is empty for the first one only.
        for _ in 0..2 {
            // Two of these fit a budget that no request holds.
            let event = json!({"text": "x".repeat(TEXT / 2)});
            peer.notify(extension::EVENT, event).await;
        }

        // The call ends with the connection, so the events stay queued until then.
        let result = connection.request("probe", None, ReplyMode::Call).await;
        assert!(
            matches!(result, Err(ConnectionError::Overflow)),
            "{result:?}"
        );
        assert!(events.recv().await.is_some());
        assert!(events.recv().await.is_none());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn untaken_progress_leaves_room_for_notifications_and_events() {
    timeout(LIMIT, async {
        let (connection, mut peer) = connect(BUDGET);
        connection.enable_extensions();
        let (_link, mut events) = connection.subscribe(false).unwrap();
        let (sender, _progress) = connection.stream_channel();
        let mut call = pin!(connection.request("stream", None, ReplyMode::Stream(sender)));
        let id = tokio::select! {
            result = &mut call => panic!("{result:?}"),
            id = peer.called() => id,
        };

        // Two items leave no room for a third, and nothing takes them.
        for _ in 0..2 {
            peer.progress(&id).await;
        }

        // From the first `recv` on, a notification that finds no room ends the connection.
        peer.request(0, 0).await;
        assert_eq!(received(&connection).await, Id::Number(0.into()));

        for _ in 0..2 {
            peer.notify("a", json!(["x".repeat(TEXT)])).await;
        }

        // The reply to a later call shows that both are queued.
        call_with_progress(&connection, &mut peer, 0).await;
        for _ in 0..2 {
            let received = connection.recv().await;
            assert!(matches!(received, Ok(Incoming::Notification { .. })));
        }

        for _ in 0..2 {
            // Two of these fit a budget that nothing else holds.
            let event = json!({"text": "x".repeat(TEXT / 2)});
            peer.notify(extension::EVENT, event).await;
        }

        call_with_progress(&connection, &mut peer, 0).await;
        for _ in 0..2 {
            assert!(events.recv().await.is_some());
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn untaken_notifications_leave_room_for_progress() {
    timeout(LIMIT, async {
        let (connection, mut peer) = connect(BUDGET);
        connection.enable_extensions();
        for _ in 0..2 {
            peer.notify("a", json!(["x".repeat(TEXT)])).await;
        }

        // The second item needs room that the notifications must not hold.
        call_with_progress(&connection, &mut peer, 2).await;
    })
    .await
    .unwrap();
}

// A stream to a peer without the extensions takes the notifications that `recv` would get.
#[tokio::test]
async fn an_untaken_plain_stream_leaves_room_for_recv() {
    timeout(LIMIT, async {
        let (connection, mut peer) = connect(BUDGET);
        // From the first `recv` on, a notification that finds no room ends the connection.
        peer.request(0, 0).await;
        assert_eq!(received(&connection).await, Id::Number(0.into()));
        let (sender, _messages) = connection.stream_channel();
        let call = connection.request("stream", None, ReplyMode::Stream(sender));
        let answer = async {
            let id = peer.called().await;
            for _ in 0..2 {
                peer.notify("a", json!(["x".repeat(TEXT)])).await;
            }

            peer.reply(id).await;
        };

        let (result, ()) = tokio::join!(call, answer);
        assert!(result.is_ok(), "{result:?}");

        // Nothing has taken the two from the stream, and these two still find room.
        for _ in 0..2 {
            peer.notify("a", json!(["x".repeat(TEXT)])).await;
        }

        // The reply to a later call confirms that the connection routed both notifications
        // before the application took either one.
        let call = connection.request("probe", None, ReplyMode::Call);
        let answer = async {
            let id = peer.called().await;
            peer.reply(id).await;
        };

        let (result, ()) = tokio::join!(call, answer);
        assert!(result.is_ok(), "{result:?}");
        for _ in 0..2 {
            let received = connection.recv().await;
            assert!(
                matches!(received, Ok(Incoming::Notification { .. })),
                "{received:?}"
            );
        }
    })
    .await
    .unwrap();
}

// Progress waits as text, so maps that would take a hundred times as much once parsed count as no
// more than their length.
#[tokio::test]
async fn a_progress_item_counts_as_the_text_that_waits() {
    timeout(LIMIT, async {
        let (connection, mut peer) = connect(BUDGET);
        connection.enable_extensions();
        let (sender, _messages) = connection.stream_channel();
        let call = connection.request("stream", None, ReplyMode::Stream(sender));
        let answer = async {
            let id = peer.called().await;
            for _ in 0..3 {
                let item = Value::Array(vec![json!({"": 0}); 50]);
                peer.send(extension::progress(&id, item).unwrap()).await;
            }

            peer.reply(id).await;
        };

        let (result, ()) = tokio::join!(call, answer);

        assert!(result.is_ok(), "{result:?}");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_progress_overflow_gives_its_room_back() {
    timeout(LIMIT, async {
        let (connection, mut peer) = connect(BUDGET);
        connection.enable_extensions();
        let (sender, mut progress) = connection.stream_channel();
        let call = connection.request("stream", None, ReplyMode::Stream(sender));
        let answer = async {
            let id = peer.called().await;
            for _ in 0..3 {
                peer.progress(&id).await;
            }
        };

        let (result, ()) = tokio::join!(call, answer);

        assert!(
            matches!(result, Err(ConnectionError::StreamOverflow)),
            "{result:?}"
        );
        for _ in 0..2 {
            assert!(progress.recv().await.is_some());
        }

        assert!(progress.recv().await.is_none());

        // The cancellation of the failed call comes first.
        assert!(matches!(peer.next().await, Message::Notification { .. }));
        // The second item of a new call needs the room of the two that were taken.
        call_with_progress(&connection, &mut peer, 2).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn an_abandoned_call_gives_back_the_room_of_its_queued_progress() {
    timeout(LIMIT, async {
        let (connection, mut peer) = connect(BUDGET);
        connection.enable_extensions();
        {
            let (sender, _progress) = connection.stream_channel();
            let mut call = pin!(connection.request("stream", None, ReplyMode::Stream(sender)));
            let id = tokio::select! {
                result = &mut call => panic!("{result:?}"),
                id = peer.called() => id,
            };

            for _ in 0..2 {
                peer.progress(&id).await;
            }

            // Both items are queued once this later message arrives.
            peer.request(0, 0).await;
            assert_eq!(received(&connection).await, Id::Number(0.into()));
        }

        // The cancellation of the abandoned call comes first.
        assert!(matches!(peer.next().await, Message::Notification { .. }));
        // The second item of a new call needs the room of the two that were dropped.
        call_with_progress(&connection, &mut peer, 2).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_dropped_stream_gives_back_its_room_while_the_peer_reads_nothing() {
    timeout(LIMIT, async {
        let limits = Limits {
            receive_buffer_bytes: BUDGET,
            ..Limits::default()
        };
        let (connection, mut peer) = connect_with(limits, 256);
        connection.enable_extensions();
        let (sender, mut unread) = connection.stream_channel();
        let mut dropped = connection
            .send_request("a", None, ReplyMode::Stream(sender))
            .await
            .unwrap();
        let first = peer.called().await;
        let (sender, _progress) = connection.stream_channel();
        let kept = connection
            .send_request("b", None, ReplyMode::Stream(sender))
            .await
            .unwrap();
        let second = peer.called().await;
        for _ in 0..2 {
            peer.progress(&first).await;
        }

        // Both items are queued once this later message arrives.
        peer.request(0, 0).await;
        assert_eq!(received(&connection).await, Id::Number(0.into()));

        // Nothing reads the pipe from here on, and this message does not fit it.
        let blocked = connection.send(Message::Notification {
            method: "a".into(),
            params: Some(raw(json!(["x".repeat(TEXT)]))),
        });
        let mut blocked = pin!(blocked);
        assert!(
            timeout(Duration::from_millis(50), &mut blocked)
                .await
                .is_err()
        );
        dropped.discard(&mut unread);

        // The second item needs the room of the two that were discarded.
        for _ in 0..2 {
            peer.progress(&second).await;
        }

        peer.reply(second).await;
        let result = kept.reply().await;
        assert!(result.is_ok(), "{result:?}");
    })
    .await
    .unwrap();
}

fn connect(budget: usize) -> (Session, Peer) {
    let limits = Limits {
        receive_buffer_bytes: budget,
        ..Limits::default()
    };

    connect_with(limits, PIPE_CAPACITY)
}

fn waiting() -> (Session, Peer, mpsc::UnboundedReceiver<()>) {
    let (seen, lines) = mpsc::unbounded_channel();
    let inspect = LineInspector(Some(Arc::new(move |line| {
        if let Line::Received(_) = line {
            let _ = seen.send(());
        }
    })));

    let limits = Limits {
        wait_when_full: true,
        receive_buffer_bytes: BUDGET,
        ..Limits::default()
    };
    let (connection, peer) = start(limits, PIPE_CAPACITY, inspect);
    connection.enable_extensions();

    (connection, peer, lines)
}

// Takes the next queued request and returns its ID.
async fn received(connection: &Session) -> Id {
    match connection.recv().await.unwrap() {
        Incoming::Request { id, .. } => id,
        other => panic!("expected a request, got {other:?}"),
    }
}

// Makes a call that the peer answers with `items` progress items and then a result, while nothing
// takes the items. The call succeeds only if the connection is still open and every item finds
// room, and by then the connection has routed all that the peer sent before.
async fn call_with_progress(connection: &Session, peer: &mut Peer, items: usize) {
    let (sender, _progress) = connection.stream_channel();
    let call = connection.request("probe", None, ReplyMode::Stream(sender));
    let answer = async {
        let id = peer.called().await;
        for _ in 0..items {
            peer.progress(&id).await;
        }

        peer.reply(id).await;
    };

    let (result, ()) = tokio::join!(call, answer);

    assert!(result.is_ok(), "{result:?}");
}
