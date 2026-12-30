//! How long the delay and the drain last, and what shutdown reports when time runs out.

use std::{
    num::NonZeroUsize,
    pin::{Pin, pin},
    sync::{Arc, Mutex, PoisonError},
    task::{Poll, Wake},
    time::{Duration, Instant, SystemTime},
};

use kelson_lifecycle::{
    Clock, DrainOutcome, Lifecycle, Permit, Phase, Shutdown, SystemClock, TimeOverflow,
};
use kelson_time::testkit::FakeClock;

use crate::support::{poll_once, register_waker};

#[test]
fn a_dyn_clock_times_both_budgets() {
    let clock = FakeClock::new();
    let mut service = Lifecycle::new();
    service.mark_ready();
    let permit = service.handle().try_admit().unwrap();

    let second = Duration::from_secs(1);
    let options = Shutdown::new(second, second);
    let mut shutdown = pin!(service.shutdown(&clock as &dyn Clock, options));
    assert!(poll_once(shutdown.as_mut()).is_pending());
    clock.advance(second).unwrap();
    assert!(poll_once(shutdown.as_mut()).is_pending());
    clock.advance(second).unwrap();

    let outcome = DrainOutcome::TimedOut { in_flight: 1 };
    assert_eq!(poll_once(shutdown), Poll::Ready(Ok(outcome)));
    drop(permit);
}

#[test]
fn a_late_controller_still_gets_the_whole_drain_budget() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let handle = service.handle();
    let _permit = handle.try_admit().unwrap();
    let clock = FakeClock::new();
    let options = Shutdown::new(Duration::from_secs(5), Duration::from_secs(2));
    let mut shutdown = pin!(service.shutdown(&clock, options));
    assert!(poll_once(shutdown.as_mut()).is_pending());

    // The controller observes the end of the delay three seconds late.
    clock.advance(Duration::from_secs(8)).unwrap();
    assert!(poll_once(shutdown.as_mut()).is_pending());
    assert!(handle.try_admit().is_none());

    clock
        .advance(Duration::from_secs(2) - Duration::from_nanos(1))
        .unwrap();
    assert!(poll_once(shutdown.as_mut()).is_pending());
    clock.advance(Duration::from_nanos(1)).unwrap();
    assert_eq!(
        poll_once(shutdown),
        Poll::Ready(Ok(DrainOutcome::TimedOut { in_flight: 1 }))
    );
}

#[test]
fn default_timeout_cancels_every_remaining_worker() {
    let clock = FakeClock::new();
    let mut service = Lifecycle::default();
    service.mark_ready();
    let handle = service.handle();
    let first = handle.try_admit().unwrap();
    let second = handle.try_admit().unwrap();

    let mut shutdown = pin!(service.shutdown(&clock, Shutdown::default()));
    assert!(poll_once(shutdown.as_mut()).is_pending());
    assert!(handle.try_admit().is_none());
    assert!(poll_once(handle.closed()).is_ready());

    clock.advance(Duration::from_secs(29)).unwrap();
    assert!(poll_once(shutdown.as_mut()).is_pending());
    assert!(poll_once(handle.stopped()).is_pending());
    let mut cancelled = pin!(first.cancelled());
    assert!(poll_once(cancelled.as_mut()).is_pending());

    clock.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(
        poll_once(shutdown),
        Poll::Ready(Ok(DrainOutcome::TimedOut { in_flight: 2 }))
    );
    assert_eq!(handle.phase(), Phase::Stopped);
    assert!(poll_once(cancelled).is_ready());
    assert!(poll_once(second.cancelled()).is_ready());
    assert!(poll_once(handle.stopped()).is_ready());
}

// A waker that moves the fake clock forward by a fixed step when woken.
struct AdvanceOnWake {
    clock: FakeClock,
    by: Duration,
}

impl Wake for AdvanceOnWake {
    fn wake(self: Arc<Self>) {
        assert_eq!(self.clock.advance(self.by), Ok(()));
    }
}

#[test]
fn notifying_listeners_counts_toward_each_shutdown_budget() {
    let budget = Duration::from_secs(30);
    for options in [
        Shutdown::new(budget, Duration::ZERO),
        Shutdown::new(Duration::ZERO, budget),
    ] {
        let clock = FakeClock::new();
        let mut service = Lifecycle::new();
        service.mark_ready();
        let handle = service.handle();
        let permit = handle.try_admit().unwrap();

        // Simulate time passing inside the first stage notification, before
        // the controller gets to poll its timer.
        let mut closed = pin!(handle.closed());
        let listener = Arc::new(AdvanceOnWake {
            clock: clock.clone(),
            by: budget,
        });
        register_waker(closed.as_mut(), listener);

        let shutdown = service.shutdown(&clock, options);
        assert_eq!(
            poll_once(shutdown),
            Poll::Ready(Ok(DrainOutcome::TimedOut { in_flight: 1 })),
            "{options:?}"
        );
        assert!(poll_once(permit.cancelled()).is_ready(), "{options:?}");
    }
}

#[test]
fn an_empty_drain_wins_a_tie_at_the_deadline() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let permit = service.handle().try_admit().unwrap();
    let clock = FakeClock::new();
    let mut shutdown = pin!(service.shutdown(&clock, Shutdown::default()));
    assert!(poll_once(shutdown.as_mut()).is_pending());

    clock.advance(Duration::from_secs(30)).unwrap();
    drop(permit);
    assert_eq!(poll_once(shutdown), Poll::Ready(Ok(DrainOutcome::Drained)));
}

// The timer releases the last permit after the controller has polled the drain.
struct ReleaseAtDeadline(Mutex<(Instant, Option<Permit>)>);

impl Clock for ReleaseAtDeadline {
    fn now(&self) -> Instant {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).0
    }

    fn wall_time(&self) -> SystemTime {
        SystemTime::now()
    }

    fn sleep_until(&self, deadline: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            let (now, permit) = &mut *self.0.lock().unwrap_or_else(PoisonError::into_inner);
            *now = deadline;
            drop(permit.take());
        })
    }
}

#[test]
fn releasing_the_last_permit_while_polling_the_timer_finishes_the_drain() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let permit = service.handle().try_admit().unwrap();
    let clock = ReleaseAtDeadline(Mutex::new((Instant::now(), Some(permit))));
    let shutdown = service.shutdown(&clock, Shutdown::default());

    assert_eq!(poll_once(shutdown), Poll::Ready(Ok(DrainOutcome::Drained)));
}

// When woken, this waker releases the permit it holds.
struct ReleaseOnWake(Mutex<Option<Permit>>);

impl Wake for ReleaseOnWake {
    fn wake(self: Arc<Self>) {
        drop(self.0.lock().unwrap_or_else(PoisonError::into_inner).take());
    }
}

#[test]
fn a_timed_out_drain_counts_permits_before_requesting_cancellation() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let handle = service.handle();
    let limit = handle.limited(NonZeroUsize::MIN);
    let limited = limit.try_admit().unwrap();
    let first = handle.try_admit().unwrap();
    let second = handle.try_admit().unwrap();

    // This permit is released as soon as cancellation is requested, so a
    // count taken after the request would miss it.
    let release = Arc::new(ReleaseOnWake(Mutex::new(handle.try_admit())));
    let mut stopped = pin!(handle.stopped());
    register_waker(stopped.as_mut(), release);

    let clock = FakeClock::new();
    let mut shutdown = pin!(service.shutdown(&clock, Shutdown::default()));
    assert!(poll_once(shutdown.as_mut()).is_pending());

    // A permit released before the deadline is not counted. The three left
    // are, including the one the cancellation releases.
    drop(second);
    clock.advance(Duration::from_secs(30)).unwrap();
    assert_eq!(
        poll_once(shutdown),
        Poll::Ready(Ok(DrainOutcome::TimedOut { in_flight: 3 }))
    );
    assert!(poll_once(stopped).is_ready());
    assert!(poll_once(first.cancelled()).is_ready());
    assert!(poll_once(limited.cancelled()).is_ready());
}

#[test]
fn clock_errors_stop_admission_without_reporting_a_timeout() {
    let clock = FakeClock::new();

    // A `Duration::MAX` budget overflows the monotonic deadline, whichever
    // wait it is for.
    for options in [
        Shutdown::new(Duration::MAX, Duration::ZERO),
        Shutdown::new(Duration::ZERO, Duration::MAX),
    ] {
        let mut service = Lifecycle::new();
        service.mark_ready();
        let handle = service.handle();
        let permit = handle.try_admit().unwrap();
        let shutdown = service.shutdown(&clock, options);
        let case = format!("{options:?}");

        assert_eq!(
            poll_once(shutdown),
            Poll::Ready(Err(TimeOverflow)),
            "{case}"
        );
        assert_eq!(handle.phase(), Phase::Stopped, "{case}");
        assert!(handle.try_admit().is_none(), "{case}");
        assert!(poll_once(permit.cancelled()).is_ready(), "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn system_clock_starts_the_budget_after_the_delay() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let permit = service.handle().try_admit().unwrap();
    let options = Shutdown::new(Duration::from_secs(5), Duration::from_secs(2));
    let start = SystemClock.now();
    let result = service.shutdown(&SystemClock, options).await;

    assert_eq!(result, Ok(DrainOutcome::TimedOut { in_flight: 1 }));
    assert_eq!(SystemClock.now() - start, Duration::from_secs(7));
    assert!(poll_once(permit.cancelled()).is_ready());
}
