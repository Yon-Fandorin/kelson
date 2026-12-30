use std::{
    sync::mpsc::sync_channel,
    thread,
    time::{Duration, Instant},
};

use super::{CAPACITY, Request, Stderr};

#[test]
fn a_zero_timeout_leaves_the_last_queue_slot_for_the_next_event() {
    let (queue, requests) = sync_channel(1);
    let stderr = Stderr { queue };

    assert!(!stderr.flush(Duration::ZERO));
    stderr.enqueue(b"last event");

    assert!(matches!(requests.try_recv(), Ok(Request::Write(bytes)) if bytes == b"last event"));
}

#[test]
fn a_full_queue_rejects_a_flush_immediately_and_keeps_the_event() {
    let (queue, requests) = sync_channel(1);
    let stderr = Stderr { queue };
    stderr.enqueue(b"queued event");

    let (done, result) = sync_channel(1);
    thread::spawn(move || {
        let _ = done.send(stderr.flush(Duration::from_secs(10)));
    });

    assert_eq!(result.recv_timeout(Duration::from_secs(5)), Ok(false));
    assert!(matches!(requests.try_recv(), Ok(Request::Write(bytes)) if bytes == b"queued event"));
}

#[test]
fn a_flush_the_writer_does_not_answer_times_out_and_stays_queued() {
    let (queue, requests) = sync_channel(1);
    let stderr = Stderr { queue };

    let timeout = Duration::from_millis(10);
    let (done, result) = sync_channel(1);
    thread::spawn(move || {
        let start = Instant::now();
        let flushed = stderr.flush(timeout);
        let _ = done.send((flushed, start.elapsed()));
    });

    let (flushed, waited) = result.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!flushed);
    assert!(waited >= timeout, "{waited:?}");
    assert!(matches!(requests.try_recv(), Ok(Request::Flush(_))));
}

#[test]
fn a_full_queue_keeps_the_first_1024_events() {
    let (queue, requests) = sync_channel(CAPACITY);
    let stderr = Stderr { queue };

    for number in 0..=1024 {
        stderr.enqueue(number.to_string().as_bytes());
    }

    let queued: Vec<_> = requests
        .try_iter()
        .map(|request| match request {
            Request::Write(bytes) => String::from_utf8(bytes).unwrap(),
            Request::Flush(_) => panic!("unexpected flush"),
        })
        .collect();
    assert_eq!(queued.len(), 1024);
    assert_eq!(queued.first().map(String::as_str), Some("0"));
    assert_eq!(queued.last().map(String::as_str), Some("1023"));
}
