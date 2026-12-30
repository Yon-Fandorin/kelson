//! Closing admission with `quiesce` and waiting on the returned drain.

use std::{pin::pin, sync::atomic::Ordering, task::Poll};

use kelson_lifecycle::{Drain, Lifecycle, Phase};

use crate::support::{poll_once, register};

#[test]
fn quiescing_during_startup_wakes_waiters_and_drains_immediately() {
    let service = Lifecycle::new();
    let handle = service.handle();
    let mut started = pin!(handle.started());
    let mut closed = pin!(handle.closed());
    let startup = register(started.as_mut());
    let listener = register(closed.as_mut());

    let drain: Drain = service.quiesce();
    assert_eq!(handle.phase(), Phase::Draining);
    assert!(handle.try_admit().is_none());
    assert!(startup.woken.load(Ordering::Relaxed));
    assert!(listener.woken.load(Ordering::Relaxed));
    assert!(poll_once(started).is_ready());
    assert!(poll_once(closed).is_ready());
    assert_eq!(poll_once(drain.wait()), Poll::Ready(()));
    assert_eq!(handle.phase(), Phase::Draining);
    assert!(poll_once(handle.stopped()).is_pending());

    drop(drain);
    assert_eq!(handle.phase(), Phase::Stopped);
    assert!(handle.try_admit().is_none());
}

#[test]
fn quiescing_closes_admission_before_waiting_for_the_last_permit() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let handle = service.handle();
    let first = handle.try_admit().unwrap();
    let last = handle.try_admit().unwrap();
    let mut closed = pin!(handle.closed());
    let listener = register(closed.as_mut());

    let drain = service.quiesce();
    assert_eq!(handle.phase(), Phase::Draining);
    assert!(handle.try_admit().is_none());
    assert!(listener.woken.load(Ordering::Relaxed));
    assert!(poll_once(closed).is_ready());
    assert!(poll_once(first.cancelled()).is_pending());

    let mut wait = pin!(drain.wait());
    assert!(poll_once(wait.as_mut()).is_pending());
    drop(first);
    let waiter = register(wait.as_mut());
    assert!(poll_once(last.cancelled()).is_pending());

    drop(last);
    assert!(waiter.woken.load(Ordering::Relaxed));
    assert!(poll_once(wait).is_ready());
    assert!(poll_once(drain.wait()).is_ready());
    assert_eq!(handle.phase(), Phase::Draining);
    assert!(handle.try_admit().is_none());
    assert!(poll_once(handle.stopped()).is_pending());
}

#[test]
fn dropping_the_drain_after_interrupting_a_wait_requests_cancellation() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let handle = service.handle();
    let permit = handle.try_admit().unwrap();
    let drain = service.quiesce();
    assert!(poll_once(drain.wait()).is_pending());
    assert_eq!(handle.phase(), Phase::Draining);

    let mut stopped = pin!(handle.stopped());
    let mut cancelled = pin!(permit.cancelled());
    let observer = register(stopped.as_mut());
    let worker = register(cancelled.as_mut());

    drop(drain);
    assert_eq!(handle.phase(), Phase::Stopped);
    assert!(handle.try_admit().is_none());
    assert!(observer.woken.load(Ordering::Relaxed));
    assert!(worker.woken.load(Ordering::Relaxed));
    assert!(poll_once(stopped).is_ready());
    assert!(poll_once(cancelled).is_ready());
}
