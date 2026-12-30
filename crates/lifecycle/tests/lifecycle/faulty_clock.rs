//! Shutdown with a clock whose sleeps panic.

use std::{
    mem,
    panic::{self, AssertUnwindSafe},
    pin::{Pin, pin},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll},
    thread,
    time::{Duration, Instant, SystemTime},
};

use kelson_lifecycle::{Clock, DrainOutcome, Lifecycle, Phase, Shutdown};
use kelson_time::testkit::FakeClock;

use crate::support::poll_once;

#[derive(Default)]
struct PanickingPayloadClock {
    clock: FakeClock,
    first_payload_dropped: Arc<AtomicBool>,
    second_payload_dropped: Arc<AtomicBool>,
}

impl Clock for PanickingPayloadClock {
    fn now(&self) -> Instant {
        self.clock.now()
    }

    fn wall_time(&self) -> SystemTime {
        self.clock.wall_time()
    }

    fn sleep_until(&self, _: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(SleepWithPanickingPayload(self))
    }
}

struct SleepWithPanickingPayload<'a>(&'a PanickingPayloadClock);

impl Future for SleepWithPanickingPayload<'_> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        Poll::Pending
    }
}

impl Drop for SleepWithPanickingPayload<'_> {
    #[expect(clippy::panic, reason = "simulates a faulty clock")]
    fn drop(&mut self) {
        panic::panic_any(FirstPanicPayload {
            dropped: self.0.first_payload_dropped.clone(),
            second_payload_dropped: self.0.second_payload_dropped.clone(),
        });
    }
}

struct FirstPanicPayload {
    dropped: Arc<AtomicBool>,
    second_payload_dropped: Arc<AtomicBool>,
}

impl Drop for FirstPanicPayload {
    #[expect(
        clippy::panic,
        reason = "simulates a panic payload with a panicking destructor"
    )]
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
        panic::panic_any(SecondPanicPayload(self.second_payload_dropped.clone()));
    }
}

struct SecondPanicPayload(Arc<AtomicBool>);

impl Drop for SecondPanicPayload {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[test]
fn a_sleep_destructor_panic_does_not_escape_a_dropped_shutdown() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let handle = service.handle();
    let clock = PanickingPayloadClock::default();
    let options = Shutdown::new(Duration::from_secs(1), Duration::ZERO);
    let mut shutdown = Box::pin(service.shutdown(&clock, options));
    assert!(poll_once(shutdown.as_mut()).is_pending());

    // Leak an escaped payload. Its destructor panics too and would hang the test harness.
    let dropped = panic::catch_unwind(AssertUnwindSafe(|| drop(shutdown))).map_err(mem::forget);
    assert!(
        dropped.is_ok(),
        "the panic of the sleep's destructor escaped"
    );
    assert_eq!(handle.phase(), Phase::Stopped);
    assert!(clock.first_payload_dropped.load(Ordering::SeqCst));
}

#[test]
fn a_sleep_destructor_panic_drops_the_first_payload_and_leaks_the_second() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let permit = service.handle().try_admit().unwrap();

    let clock = PanickingPayloadClock::default();
    let options = Shutdown::new(Duration::ZERO, Duration::from_secs(10));
    let mut shutdown = pin!(service.shutdown(&clock, options));

    assert!(poll_once(shutdown.as_mut()).is_pending());
    assert!(!clock.first_payload_dropped.load(Ordering::SeqCst));
    assert!(!clock.second_payload_dropped.load(Ordering::SeqCst));

    drop(permit);
    assert_eq!(poll_once(shutdown), Poll::Ready(Ok(DrainOutcome::Drained)));
    assert!(clock.first_payload_dropped.load(Ordering::SeqCst));
    assert!(!clock.second_payload_dropped.load(Ordering::SeqCst));
}

// A guard whose destructor panics, as a faulty clock's sleep might hold.
struct Bomb;

impl Drop for Bomb {
    #[expect(clippy::panic, reason = "simulates a faulty clock")]
    fn drop(&mut self) {
        panic!("sleep dropped")
    }
}

// Records whether it was dropped while the thread was panicking.
struct Probe(Arc<AtomicBool>);

impl Drop for Probe {
    fn drop(&mut self) {
        self.0.store(thread::panicking(), Ordering::SeqCst);
    }
}

// A sleep that panics when polled and again when dropped. Fields drop in
// declaration order, so the probe runs before the bomb.
struct PanickingSleep(
    #[expect(dead_code, reason = "only its destructor matters")] Probe,
    Bomb,
);

impl Future for PanickingSleep {
    type Output = ();

    #[expect(clippy::panic, reason = "simulates a faulty clock")]
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        panic!("sleep failed")
    }
}

// A fake clock whose sleeps panic when polled and when dropped.
struct PanickingClock {
    clock: FakeClock,
    dropped_unwinding: Arc<AtomicBool>,
}

impl Clock for PanickingClock {
    fn now(&self) -> Instant {
        self.clock.now()
    }

    fn wall_time(&self) -> SystemTime {
        self.clock.wall_time()
    }

    fn sleep_until(&self, _: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(PanickingSleep(Probe(self.dropped_unwinding.clone()), Bomb))
    }
}

#[test]
fn a_sleep_panic_reaches_the_caller_when_dropping_the_sleep_panics_too() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let dropped_unwinding = Arc::new(AtomicBool::new(false));
    let clock = PanickingClock {
        clock: FakeClock::new(),
        dropped_unwinding: dropped_unwinding.clone(),
    };
    // The shutdown sleeps for the delay first.
    let options = Shutdown::new(Duration::from_secs(1), Duration::from_secs(10));

    let caught = panic::catch_unwind(AssertUnwindSafe(|| {
        poll_once(service.shutdown(&clock, options))
    }));

    let payload = caught.unwrap_err();
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"sleep failed"));
    // The sleep was dropped during the unwinding, where a second panic that
    // escaped would abort the process.
    assert!(dropped_unwinding.load(Ordering::SeqCst));
}
