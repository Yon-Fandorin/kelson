//! The phases a shutdown goes through, including one cut short.

use std::{pin::pin, sync::atomic::Ordering, task::Poll, time::Duration};

use kelson_lifecycle::{DrainOutcome, Lifecycle, Phase, Shutdown};
use kelson_time::testkit::FakeClock;

use crate::support::{poll_once, register};

#[test]
fn startup_shutdown_skips_the_delay_and_never_admits() {
    let service = Lifecycle::new();
    let handle = service.handle();
    assert_eq!(handle.phase(), Phase::Starting);
    assert!(handle.try_admit().is_none());
    assert!(poll_once(handle.draining()).is_pending());
    assert!(poll_once(handle.closed()).is_pending());

    let options = Shutdown::new(Duration::MAX, Duration::MAX);
    let clock = FakeClock::new();
    let shutdown = service.shutdown(&clock, options);
    assert_eq!(poll_once(shutdown), Poll::Ready(Ok(DrainOutcome::Drained)));
    assert_eq!(handle.phase(), Phase::Stopped);
    assert!(handle.try_admit().is_none());
    assert!(poll_once(handle.draining()).is_ready());
    assert!(poll_once(handle.closed()).is_ready());
}

#[test]
fn readiness_drops_before_admission_closes_and_all_permits_count() {
    let clock = FakeClock::new();
    let mut service = Lifecycle::new();
    let handle = service.handle();
    let mut closed = pin!(handle.closed());
    assert!(poll_once(closed.as_mut()).is_pending());

    service.mark_ready();
    service.mark_ready();
    assert_eq!(handle.phase(), Phase::Ready);
    let first = handle.try_admit().unwrap();
    let mut draining = pin!(handle.draining());
    let listener = register(draining.as_mut());

    let delay = Duration::from_secs(5);
    let options = Shutdown::new(delay, Duration::from_secs(1));
    let mut shutdown = pin!(service.shutdown(&clock, options));
    // Readiness stays on until the first poll.
    assert_eq!(handle.phase(), Phase::Ready);
    assert!(poll_once(shutdown.as_mut()).is_pending());
    assert_eq!(handle.phase(), Phase::Draining);
    assert!(poll_once(handle.started()).is_ready());
    assert!(listener.woken.load(Ordering::Relaxed));
    assert!(poll_once(draining).is_ready());
    assert!(poll_once(closed.as_mut()).is_pending());

    clock.advance(delay - Duration::from_nanos(1)).unwrap();
    assert!(poll_once(shutdown.as_mut()).is_pending());
    assert!(poll_once(closed.as_mut()).is_pending());
    let last = handle.clone().try_admit().unwrap();

    clock.advance(Duration::from_nanos(1)).unwrap();
    assert!(poll_once(shutdown.as_mut()).is_pending());
    assert!(poll_once(closed).is_ready());
    assert!(poll_once(handle.draining()).is_ready());
    assert!(handle.try_admit().is_none());
    assert_eq!(handle.phase(), Phase::Draining);

    drop(first);
    assert!(poll_once(shutdown.as_mut()).is_pending());
    assert!(poll_once(last.cancelled()).is_pending());

    drop(last);
    assert_eq!(poll_once(shutdown), Poll::Ready(Ok(DrainOutcome::Drained)));
    assert_eq!(handle.phase(), Phase::Stopped);
}

#[test]
fn dropping_shutdown_before_or_during_either_wait_stops_work() {
    // The cases drop the shutdown unpolled, during the delay, and during the
    // permit wait.
    for (delay, polled) in [
        (Duration::ZERO, false),
        (Duration::from_secs(1), true),
        (Duration::ZERO, true),
    ] {
        let mut service = Lifecycle::new();
        service.mark_ready();
        let handle = service.handle();
        let permit = handle.try_admit().unwrap();
        let clock = FakeClock::new();
        let options = Shutdown::new(delay, Duration::from_secs(10));
        let mut shutdown = Box::pin(service.shutdown(&clock, options));
        let case = format!("delay {delay:?}, polled {polled}");
        if polled {
            assert!(poll_once(shutdown.as_mut()).is_pending(), "{case}");
        }

        drop(shutdown);
        assert_eq!(handle.phase(), Phase::Stopped, "{case}");
        assert!(handle.try_admit().is_none(), "{case}");
        assert!(poll_once(handle.closed()).is_ready(), "{case}");
        assert!(poll_once(permit.cancelled()).is_ready(), "{case}");
    }
}
