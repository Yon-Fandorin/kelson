//! How concurrency limits share capacity and count work during shutdown.

use std::{num::NonZeroUsize, pin::pin, sync::atomic::Ordering, task::Poll, time::Duration};

use kelson_lifecycle::{
    AdmitError, ConcurrencyLimit, DrainOutcome, Lifecycle, LimitedPermit, Shutdown,
};
use kelson_time::testkit::FakeClock;

use crate::support::{poll_once, register};

#[test]
fn a_limit_above_the_semaphore_maximum_still_admits_work() {
    let mut service = Lifecycle::new();
    let limit = service.handle().limited(NonZeroUsize::MAX);
    service.mark_ready();

    assert!(limit.try_admit().is_ok());
}

#[test]
fn only_clones_share_capacity_and_rejections_leave_no_work_to_drain() {
    let mut service = Lifecycle::new();
    let handle = service.handle();
    let limit: ConcurrencyLimit = handle.limited(NonZeroUsize::MIN);
    let shared = limit.clone();
    assert_eq!(limit.try_admit().unwrap_err(), AdmitError::Inactive);
    assert!(matches!(
        poll_once(limit.admit()),
        Poll::Ready(Err(AdmitError::Inactive))
    ));

    service.mark_ready();
    let permit: LimitedPermit = limit.try_admit().unwrap();
    let error = shared.try_admit().unwrap_err();
    assert_eq!(error, AdmitError::AtCapacity);
    assert_eq!(
        error.to_string(),
        "all slots for this concurrency limit are in use"
    );
    let other = handle.limited(NonZeroUsize::MIN);
    let independent = other.try_admit().unwrap();
    drop(permit);
    drop(shared.try_admit().unwrap());
    drop(independent);

    let drain = service.quiesce();
    let closed = handle.limited(NonZeroUsize::MIN);
    assert_eq!(closed.try_admit().unwrap_err(), AdmitError::Inactive);
    assert!(poll_once(drain.wait()).is_ready());
}

#[test]
fn a_limit_at_capacity_reports_inactive_after_admission_closes() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let handle = service.handle();
    let clock = FakeClock::new();
    let second = Duration::from_secs(1);
    let mut shutdown = pin!(service.shutdown(&clock, Shutdown::new(second, second)));
    assert!(poll_once(shutdown.as_mut()).is_pending());

    let limit = handle.limited(NonZeroUsize::MIN);
    let Poll::Ready(Ok(permit)) = poll_once(limit.admit()) else {
        panic!("the shutdown delay still admits work");
    };

    assert_eq!(limit.try_admit().unwrap_err(), AdmitError::AtCapacity);
    let mut waiting = pin!(limit.admit());
    let listener = register(waiting.as_mut());
    assert_eq!(handle.in_flight(), 1);

    clock.advance(second).unwrap();
    assert!(poll_once(shutdown.as_mut()).is_pending());
    assert!(listener.woken.load(Ordering::Relaxed));
    assert!(matches!(
        poll_once(waiting),
        Poll::Ready(Err(AdmitError::Inactive))
    ));
    assert_eq!(limit.try_admit().unwrap_err(), AdmitError::Inactive);
    assert!(poll_once(permit.cancelled()).is_pending());

    clock.advance(second).unwrap();
    assert_eq!(
        poll_once(shutdown),
        Poll::Ready(Ok(DrainOutcome::TimedOut { in_flight: 1 }))
    );
    assert!(poll_once(permit.cancelled()).is_ready());
    assert_eq!(limit.try_admit().unwrap_err(), AdmitError::Inactive);
    let stopped = handle.limited(NonZeroUsize::MIN);
    assert_eq!(stopped.try_admit().unwrap_err(), AdmitError::Inactive);
}

#[test]
fn dropping_the_first_waiter_passes_its_reserved_slot_to_the_next() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let limit = service.handle().limited(NonZeroUsize::MIN);
    let held = limit.try_admit().unwrap();
    let mut first = Box::pin(limit.admit());
    let mut next = pin!(limit.admit());
    let first_wake = register(first.as_mut());
    let next_wake = register(next.as_mut());

    drop(held);
    assert!(first_wake.woken.load(Ordering::Relaxed));
    assert!(!next_wake.woken.load(Ordering::Relaxed));
    assert_eq!(limit.try_admit().unwrap_err(), AdmitError::AtCapacity);

    drop(first);
    assert!(next_wake.woken.load(Ordering::Relaxed));
    let Poll::Ready(Ok(permit)) = poll_once(next) else {
        panic!("the next waiter should own the slot");
    };

    assert_eq!(limit.try_admit().unwrap_err(), AdmitError::AtCapacity);
    let drain = service.quiesce();
    assert!(poll_once(drain.wait()).is_pending());
    drop(permit);
    assert!(poll_once(drain.wait()).is_ready());
}

#[test]
fn a_waiter_with_a_reserved_slot_does_not_hold_up_the_drain() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let limit = service.handle().limited(NonZeroUsize::MIN);
    let held = limit.try_admit().unwrap();
    let mut waiting = pin!(limit.admit());
    assert!(poll_once(waiting.as_mut()).is_pending());

    drop(held);
    let drain = service.quiesce();
    assert!(poll_once(drain.wait()).is_ready());
    assert!(matches!(
        poll_once(waiting),
        Poll::Ready(Err(AdmitError::Inactive))
    ));
}

#[test]
fn a_limit_of_two_rejects_the_third_concurrent_unit_of_work() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let two = NonZeroUsize::new(2).unwrap();
    let limit = service.handle().limited(two);

    let _first = limit.try_admit().unwrap();
    let _second = limit.try_admit().unwrap();
    assert_eq!(limit.try_admit().unwrap_err(), AdmitError::AtCapacity);
}

#[test]
fn ordinary_permits_share_the_drain_without_using_slots() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let handle = service.handle();
    let limit = handle.limited(NonZeroUsize::MIN);
    let first = handle.try_admit().unwrap();
    let limited = limit.try_admit().unwrap();
    let second = handle.try_admit().unwrap();
    assert_eq!(handle.in_flight(), 3);

    let drain = service.quiesce();
    assert!(poll_once(drain.wait()).is_pending());

    drop(second);
    drop(first);
    assert_eq!(handle.in_flight(), 1);
    let mut retry = pin!(drain.wait());
    assert!(poll_once(retry.as_mut()).is_pending());
    assert!(poll_once(limited.cancelled()).is_pending());
    drop(limited);
    assert_eq!(handle.in_flight(), 0);
    assert!(poll_once(retry).is_ready());
}
