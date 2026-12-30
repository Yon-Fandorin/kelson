//! Checks how SystemClock uses wall time and Tokio timers.

#[path = "support/near_instant_limit.rs"]
mod near_instant_limit;

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
use std::future;
use std::{
    array,
    panic::{self, AssertUnwindSafe},
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
    time::{Duration, SystemTime},
};

use kelson_time::{Clock, SystemClock};
use tokio::{runtime::Builder, task, time};

use self::near_instant_limit::near_instant_limit;

#[tokio::test(start_paused = true)]
async fn deadlines_follow_the_runtime_clock_but_wall_time_does_not() {
    let clock = SystemClock;
    // Read wall time before the jump so that a reading anchored to Tokio's clock would drift.
    let _ = clock.wall_time();
    let start = clock.now();
    let deadline = start + Duration::from_secs(2 * 24 * 60 * 60 + 30);

    clock.sleep_until(deadline).await;

    assert_eq!(clock.now(), deadline);

    // The system clock can step backwards between two readings, so only one of a few samples has
    // to be in order. A wall time anchored to Tokio's clock is days ahead in every sample.
    const SAMPLES: usize = 3;
    let samples: [_; SAMPLES] = array::from_fn(|_| {
        let before = SystemTime::now();
        let wall = clock.wall_time();
        let after = SystemTime::now();

        (before, wall, after)
    });

    assert!(
        samples
            .iter()
            .any(|(before, wall, after)| before <= wall && wall <= after),
        "{samples:?}"
    );
}

#[test]
fn elapsed_deadlines_need_no_runtime() {
    let mut context = Context::from_waker(Waker::noop());
    let wait = SystemClock.sleep_until(SystemClock.now());
    assert_eq!(pin!(wait).poll(&mut context), Poll::Ready(()));
}

#[test]
fn future_deadlines_panic_when_first_polled_outside_a_runtime() {
    let clock = SystemClock;
    let deadline = clock.now() + Duration::from_secs(60 * 60);
    let mut wait = pin!(clock.sleep_until(deadline));
    let mut context = Context::from_waker(Waker::noop());

    let result = panic::catch_unwind(AssertUnwindSafe(|| wait.as_mut().poll(&mut context)));
    assert!(result.is_err());
}

#[test]
fn pending_wait_panics_in_another_runtime_after_its_timer_runtime_shuts_down() {
    let registration_runtime = Builder::new_current_thread().enable_time().build().unwrap();
    let polling_runtime = Builder::new_current_thread().enable_time().build().unwrap();

    let registration_guard = registration_runtime.enter();
    let clock = SystemClock;
    let deadline = clock.now() + Duration::from_secs(60 * 60);
    let mut wait = pin!(clock.sleep_until(deadline));
    let mut context = Context::from_waker(Waker::noop());
    assert!(wait.as_mut().poll(&mut context).is_pending());

    drop(registration_guard);
    drop(registration_runtime);

    let _polling_guard = polling_runtime.enter();
    let result = panic::catch_unwind(AssertUnwindSafe(|| wait.as_mut().poll(&mut context)));
    assert!(result.is_err());
}

#[test]
fn a_timer_that_finishes_before_the_clock_gets_there_is_followed_by_another() {
    let paused = || {
        Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap()
    };

    let runtimes = [paused(), paused(), paused()];

    let clock = SystemClock;
    let starts = runtimes
        .each_ref()
        .map(|runtime| runtime.block_on(async { clock.now() }));
    let start = starts.into_iter().max().unwrap();

    let mut wait = clock.sleep_until(start + Duration::from_secs(1));
    let wakes = Arc::new(WakeFlag::default());
    let waker = Waker::from(wakes.clone());
    let mut context = Context::from_waker(&waker);

    // Each runtime fires its timer, and the clock of the next one is back at the same reading.
    for (runtime, own_start) in runtimes.iter().zip(starts) {
        runtime.block_on(async {
            time::advance(start - own_start).await;
            assert_eq!(clock.now(), start);
            assert!(wait.as_mut().poll(&mut context).is_pending());
            time::sleep(Duration::from_secs(2)).await;
            assert!(wakes.0.swap(false, Ordering::Relaxed));
        });
    }

    runtimes[2].block_on(async {
        assert_eq!(wait.as_mut().poll(&mut context), Poll::Ready(()));
    });
}

// A jump of 2^55 seconds fits Linux's 64-bit Instant but exceeds Tokio's millisecond counter.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[tokio::test(start_paused = true)]
async fn a_saturated_timer_never_completes_a_wait_for_a_future_deadline() {
    use std::sync::atomic::AtomicUsize;

    time::advance(Duration::from_secs(1 << 55)).await;
    let now = SystemClock.now();
    let deadline = now + Duration::from_secs(1);

    let polls = Arc::new(AtomicUsize::new(0));
    let counted = polls.clone();
    let mut wait = SystemClock.sleep_until(deadline);
    let wait = tokio::spawn(future::poll_fn(move |cx| {
        counted.fetch_add(1, Ordering::Relaxed);

        wait.as_mut().poll(cx)
    }));

    for _ in 0..16 {
        task::yield_now().await;
    }

    assert!(!wait.is_finished());
    assert_eq!(SystemClock.now(), now);
    // A wait that started one finished timer after another would keep waking its task.
    assert!(polls.load(Ordering::Relaxed) <= 2, "{polls:?}");
    wait.abort();

    // A passed deadline needs no timer, even here.
    SystemClock.sleep_until(now).await;
}

#[tokio::test(start_paused = true)]
async fn a_long_wait_does_not_wake_its_task_each_day() {
    let clock = SystemClock;
    let day = Duration::from_secs(24 * 60 * 60);
    let deadline = clock.now() + 3 * day;
    let mut wait = clock.sleep_until(deadline);
    let wakes = Arc::new(WakeFlag::default());
    let waker = Waker::from(wakes.clone());
    let mut context = Context::from_waker(&waker);
    assert!(wait.as_mut().poll(&mut context).is_pending());

    clock.sleep(2 * day).await;
    assert!(!wakes.0.load(Ordering::Relaxed));

    clock.sleep_until(deadline).await;
    assert!(wakes.0.load(Ordering::Relaxed));
    assert!(wait.as_mut().poll(&mut context).is_ready());
}

#[tokio::test(start_paused = true)]
async fn a_deadline_near_the_instant_limit_stays_pending() {
    let clock = SystemClock;
    let deadline = near_instant_limit(clock.now());
    let mut wait = clock.sleep_until(deadline);
    let mut context = Context::from_waker(Waker::noop());
    assert!(wait.as_mut().poll(&mut context).is_pending());

    let next = clock.now() + Duration::from_secs(1);
    clock.sleep_until(next).await;
    assert_eq!(clock.now(), next);
    assert!(wait.as_mut().poll(&mut context).is_pending());

    // The original wait could not register its timer, even if time later reaches the deadline.
    time::advance(deadline - clock.now()).await;
    assert_eq!(clock.now(), deadline);
    assert!(wait.as_mut().poll(&mut context).is_pending());
}

#[tokio::test(start_paused = true)]
async fn rounding_near_the_instant_limit_never_completes_the_wait() {
    let clock = SystemClock;
    let start = clock.now();
    let deadline = near_instant_limit(start);
    time::advance(deadline - start - Duration::from_nanos(1)).await;

    let wakes = Arc::new(WakeFlag::default());
    let waker = Waker::from(wakes.clone());
    let mut context = Context::from_waker(&waker);
    let mut wait = clock.sleep_until(deadline);
    assert!(wait.as_mut().poll(&mut context).is_pending());
    // Yields let the runtime's timer driver run.
    for _ in 0..16 {
        task::yield_now().await;
    }

    assert!(!wakes.0.load(Ordering::Relaxed));
    assert!(wait.as_mut().poll(&mut context).is_pending());

    // A passed deadline needs no timer, even here.
    clock.sleep_until(start).await;
}

#[derive(Default)]
struct WakeFlag(AtomicBool);

impl Wake for WakeFlag {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::Relaxed);
    }
}
