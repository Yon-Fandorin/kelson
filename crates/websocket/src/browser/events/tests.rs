use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};

use super::{Events, update};
use crate::{MAX_MESSAGE_SIZE, WebSocketError, browser::queue::Message};

const MIB: usize = 1024 * 1024;

#[test]
fn the_first_1024_messages_arrive_in_order_before_overflow() {
    let mut events = Events::default();
    for n in 1..=1024 {
        events.push(Ok(Message::Text(n.to_string())), MAX_MESSAGE_SIZE);
    }

    assert_eq!(events.queued(), 1024);
    assert!(!events.ended());
    events.push(Ok(Message::Binary), MAX_MESSAGE_SIZE);
    events.close(true, 1000);
    assert_eq!(events.peer_close_code, None);

    for n in 1..=1024 {
        assert_eq!(next(&mut events).unwrap(), Some(n.to_string()));
    }

    assert_eq!(events.queued(), 0);
    assert!(matches!(next(&mut events), Err(WebSocketError::Overflow)));
    assert!(matches!(next(&mut events), Err(WebSocketError::Closed)));
}

#[test]
fn one_utf8_byte_over_the_buffer_ends_the_connection() {
    let mut events = Events::default();
    events.push(Ok(Message::Text("a".repeat(64 * MIB - 3))), 64 * MIB);
    events.push(Ok(Message::Text("가".into())), 64 * MIB);
    events.push(Ok(Message::Binary), 64 * MIB);
    assert!(!events.ended());

    events.push(Ok(Message::Text("b".into())), 64 * MIB);
    assert!(events.ended());
    assert_eq!(next(&mut events).unwrap().unwrap().len(), 64 * MIB - 3);
    assert_eq!(next(&mut events).unwrap().as_deref(), Some("가"));
    assert!(matches!(next(&mut events), Err(WebSocketError::Binary)));
    assert!(matches!(next(&mut events), Err(WebSocketError::Overflow)));
}

#[test]
fn reading_a_message_returns_its_bytes_to_the_queue() {
    let mut events = Events {
        open: true,
        ..Events::default()
    };
    let limit = 64 * MIB + 1;
    events.push(Ok(Message::Text("a".repeat(limit))), limit);
    assert_eq!(next(&mut events).unwrap().unwrap().len(), limit);
    events.push(Ok(Message::Text("가".into())), limit);
    events.close(true, 1008);

    assert_eq!(next(&mut events).unwrap().as_deref(), Some("가"));
    assert_eq!(next(&mut events).unwrap(), None);
    assert_eq!(events.peer_close_code, Some(1008));
    assert!(matches!(next(&mut events), Err(WebSocketError::Closed)));
}

#[test]
fn each_update_wakes_only_the_current_waiter() {
    #[derive(Default)]
    struct Wakes(AtomicUsize);

    impl Wake for Wakes {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    let mut events = RefCell::new(Events::default());
    let reads = Arc::new(Wakes::default());
    let writes = Arc::new(Wakes::default());
    let reader = Waker::from(reads.clone());
    let writer = Waker::from(writes.clone());
    let mut read = Context::from_waker(&reader);
    let mut write = Context::from_waker(&writer);

    assert!(events.get_mut().poll_open(&mut write).is_pending());
    update(&events, |events| events.open = true);
    assert_eq!(writes.0.load(Ordering::Relaxed), 1);
    assert!(matches!(
        events.get_mut().poll_open(&mut write),
        Poll::Ready(Ok(()))
    ));

    let stale = Arc::new(Wakes::default());
    let cancelled = Waker::from(stale.clone());
    assert!(
        events
            .get_mut()
            .poll_message(&mut Context::from_waker(&cancelled))
            .is_pending()
    );
    assert!(events.get_mut().poll_message(&mut read).is_pending());
    assert!(events.get_mut().poll_end(&mut write).is_pending());
    update(&events, |events| events.push(Ok(Message::Binary), 4));
    assert_eq!(reads.0.load(Ordering::Relaxed), 1);
    assert_eq!(writes.0.load(Ordering::Relaxed), 1);
    assert_eq!(stale.0.load(Ordering::Relaxed), 0);
    assert!(matches!(
        next(events.get_mut()),
        Err(WebSocketError::Binary)
    ));

    assert!(events.get_mut().poll_message(&mut read).is_pending());
    update(&events, Events::start_close);
    assert_eq!(reads.0.load(Ordering::Relaxed), 2);
    assert_eq!(writes.0.load(Ordering::Relaxed), 2);
    assert!(matches!(
        next(events.get_mut()),
        Err(WebSocketError::Closed)
    ));
    assert!(events.get_mut().poll_end(&mut write).is_pending());
    update(&events, |events| events.close(true, 1000));
    assert!(matches!(
        events.get_mut().poll_end(&mut write),
        Poll::Ready(Ok(()))
    ));
    assert_eq!(events.get_mut().peer_close_code, None);
}

fn next(events: &mut Events) -> Result<Option<String>, WebSocketError> {
    let Poll::Ready(result) = events.poll_message(&mut Context::from_waker(Waker::noop())) else {
        panic!("expected a message or a terminal error");
    };

    result
}
