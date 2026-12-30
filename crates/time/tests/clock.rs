//! Checks wall time conversion, default clock methods and forwarding through pointers.

#[path = "support/near_instant_limit.rs"]
mod near_instant_limit;

use std::{
    future,
    pin::{Pin, pin},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Waker},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use kelson_time::{Clock, SystemClock, TimeOverflow};
use tokio::time;

use self::near_instant_limit::near_instant_limit;

#[test]
fn wall_deadlines_use_the_monotonic_reading_taken_first() {
    struct OrderedClock {
        instant: Instant,
        wall: SystemTime,
        read_now: AtomicBool,
    }

    impl Clock for OrderedClock {
        fn now(&self) -> Instant {
            assert!(!self.read_now.swap(true, Ordering::Relaxed));

            self.instant
        }

        fn wall_time(&self) -> SystemTime {
            assert!(self.read_now.swap(false, Ordering::Relaxed));

            self.wall
        }

        fn sleep_until(&self, _: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
            unreachable!()
        }
    }

    let second = Duration::from_secs(1);
    let last = near_instant_limit(Instant::now());
    let clock = OrderedClock {
        instant: last - second,
        wall: UNIX_EPOCH + second,
        read_now: AtomicBool::new(false),
    };

    assert_eq!(clock.deadline_at(clock.wall - second), Some(clock.instant));
    assert_eq!(clock.deadline_at(clock.wall), Some(clock.instant));
    assert_eq!(clock.deadline_at(clock.wall + second), Some(last));
    assert_eq!(clock.deadline_at(clock.wall + 2 * second), None);
}

#[tokio::test(start_paused = true)]
async fn a_sleep_counts_from_the_call() {
    let clock = SystemClock;
    let start = clock.now();
    let wait = clock.sleep(Duration::from_secs(10));
    time::advance(Duration::from_secs(4)).await;

    wait.await;

    assert_eq!(clock.now(), start + Duration::from_secs(10));
}

#[tokio::test(start_paused = true)]
async fn a_sleep_too_long_to_add_to_now_never_completes() {
    let mut wait = SystemClock.sleep(Duration::MAX);
    let mut context = Context::from_waker(Waker::noop());

    assert!(wait.as_mut().poll(&mut context).is_pending());
    time::advance(Duration::from_secs(365 * 24 * 60 * 60)).await;
    assert!(wait.as_mut().poll(&mut context).is_pending());
}

#[tokio::test(start_paused = true)]
async fn a_shared_dyn_clock_waits_like_the_clock_it_holds() {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let start = clock.now();

    clock.sleep_until(start + Duration::from_secs(1)).await;
    clock.sleep(Duration::from_secs(1)).await;

    assert_eq!(clock.now(), start + Duration::from_secs(2));
    assert_eq!(format!("{clock:?}"), "Clock { .. }");
}

#[test]
fn borrowed_boxed_and_shared_clocks_keep_their_overrides() {
    fn check(clock: impl Clock) {
        assert_eq!(clock.deadline_at(UNIX_EPOCH), None);
        let mut context = Context::from_waker(Waker::noop());
        let wait = clock.sleep(Duration::from_secs(60));
        assert_eq!(pin!(wait).poll(&mut context), Poll::Ready(()));
    }

    let borrowed: &dyn Clock = &CustomClock;
    let boxed: Box<dyn Clock> = Box::new(CustomClock);
    let shared: Arc<dyn Clock> = Arc::new(CustomClock);
    check(borrowed);
    check(boxed);
    check(shared);
}

#[test]
fn the_overflow_error_mentions_the_range() {
    assert!(TimeOverflow.to_string().contains("range"));
}

// Both overrides give a different result from the default implementation.
struct CustomClock;

impl Clock for CustomClock {
    fn now(&self) -> Instant {
        SystemClock.now()
    }

    fn wall_time(&self) -> SystemTime {
        SystemClock.wall_time()
    }

    fn deadline_at(&self, _: SystemTime) -> Option<Instant> {
        None
    }

    fn sleep_until(&self, _: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(future::pending())
    }

    fn sleep(&self, _: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(future::ready(()))
    }
}
