//! Checks deadlines without starting a runtime or waiting for real time.

use std::{
    pin::{Pin, pin},
    sync::{
        Arc, Barrier,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use kelson_time::{Clock, TimeOverflow, testkit::FakeClock};

#[test]
fn clones_share_time_and_separate_clocks_stay_independent() {
    let start = UNIX_EPOCH + Duration::from_secs(100);
    let clock = FakeClock::at(start);
    let shared = clock.clone();
    let separate = FakeClock::default();
    let now = shared.now();
    let delay = Duration::from_secs(5);

    clock.advance(delay).unwrap();

    assert_eq!(shared.now(), now + delay);
    assert_eq!(shared.wall_time(), start + delay);
    assert_eq!(separate.wall_time(), UNIX_EPOCH);
}

#[test]
fn small_advances_add_up_even_when_wall_time_has_coarser_precision() {
    // On Linux, adding each step to wall time passes too. Only a coarser wall clock, such as
    // the 100 ns ticks on Windows, tells that apart.
    let clock = FakeClock::new();
    for _ in 0..1000 {
        clock.advance(Duration::from_nanos(1)).unwrap();
    }

    assert_eq!(clock.wall_time(), UNIX_EPOCH + Duration::from_micros(1));
}

#[test]
fn wall_changes_wake_a_clone_without_advancing_its_deadline() {
    let clock = FakeClock::new();
    let service = clock.clone();
    let step = Duration::from_secs(1);
    clock.advance(step).unwrap();
    let now = service.now();
    let mut wait = pin!(service.sleep_until(now + step));

    for at in [UNIX_EPOCH + step * 10, UNIX_EPOCH - step] {
        let signal = poll_pending(wait.as_mut());
        clock.set_wall(at);
        assert!(signal.was_woken(), "{at:?}");
        assert_eq!(service.wall_time(), at);
        assert_eq!(service.now(), now, "{at:?}");
    }

    let signal = poll_pending(wait.as_mut());
    clock.advance(step).unwrap();
    assert!(signal.was_woken());
    assert_eq!(service.wall_time(), UNIX_EPOCH);
    assert_eq!(poll_once(wait), Poll::Ready(()));
}

#[test]
fn setting_the_same_wall_time_preserves_partial_ticks_without_waking_sleepers() {
    let clock = FakeClock::new();
    let service = clock.clone();
    let start = UNIX_EPOCH + Duration::from_secs(1);
    clock.set_wall(start);
    let half_tick = Duration::from_nanos(50);
    clock.advance(half_tick).unwrap();
    let mut wait = pin!(service.sleep_until(service.now() + Duration::from_secs(1)));
    let signal = poll_pending(wait.as_mut());

    clock.set_wall(service.wall_time());
    assert!(!signal.was_woken());
    // Moving the base in that call would drop the first half tick. Only a wall clock with ticks
    // coarser than 50 ns, as on Windows, shows it.
    clock.advance(half_tick).unwrap();
    assert_eq!(service.wall_time(), start + Duration::from_nanos(100));
}

#[test]
fn a_wait_stays_pending_until_the_exact_deadline() {
    let clock = FakeClock::new();
    let service = clock.clone();
    let deadline = service.now() + Duration::from_secs(30);
    let mut wait = pin!(service.sleep_until(deadline));

    assert_eq!(poll_once(wait.as_mut()), Poll::Pending);
    clock.advance(Duration::from_secs(29)).unwrap();
    let signal = poll_pending(wait.as_mut());

    clock.advance(Duration::from_secs(1)).unwrap();
    assert!(signal.was_woken());
    assert_eq!(poll_once(wait), Poll::Ready(()));
}

#[test]
fn time_can_pass_before_the_first_poll() {
    let clock = FakeClock::new();
    let service = clock.clone();
    let deadline = service.now() + Duration::from_secs(1);
    let wait = service.sleep_until(deadline);
    clock.advance(Duration::from_secs(2)).unwrap();

    assert_eq!(poll_once(wait), Poll::Ready(()));
    let late = service.sleep_until(deadline);
    assert_eq!(poll_once(late), Poll::Ready(()));
}

#[test]
fn advancing_wakes_both_waiters_and_leaves_another_clock_alone() {
    let clock = FakeClock::new();
    let service = clock.clone();
    let separate = FakeClock::new();
    let delay = Duration::from_secs(1);
    let deadline = service.now() + delay;
    let mut first = pin!(service.sleep_until(deadline));
    let mut second = pin!(service.sleep_until(deadline));
    let mut independent = pin!(separate.sleep_until(separate.now() + delay));
    let first_signal = poll_pending(first.as_mut());
    let second_signal = poll_pending(second.as_mut());
    let independent_signal = poll_pending(independent.as_mut());

    clock.advance(Duration::ZERO).unwrap();
    assert!(!first_signal.was_woken());
    assert!(!second_signal.was_woken());

    clock.advance(delay).unwrap();
    assert!(first_signal.was_woken());
    assert!(second_signal.was_woken());
    assert!(!independent_signal.was_woken());
}

#[test]
fn dropping_one_wait_does_not_cancel_others() {
    let clock = FakeClock::new();
    let service = clock.clone();
    let start = service.now();
    let first = start + Duration::from_secs(1);
    let last = start + Duration::from_secs(2);
    let mut cancelled = Box::pin(service.sleep_until(first));
    let mut remaining = pin!(service.sleep_until(first));
    let mut later = pin!(service.sleep_until(last));

    let cancelled_signal = poll_pending(cancelled.as_mut());
    let remaining_signal = poll_pending(remaining.as_mut());
    assert_eq!(poll_once(later.as_mut()), Poll::Pending);
    drop(cancelled);

    clock.advance(Duration::from_secs(1)).unwrap();
    assert!(!cancelled_signal.was_woken());
    assert!(remaining_signal.was_woken());
    assert_eq!(poll_once(remaining), Poll::Ready(()));
    assert_eq!(poll_once(later.as_mut()), Poll::Pending);

    clock.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(poll_once(later), Poll::Ready(()));
}

#[test]
fn overflow_leaves_both_readings_unchanged() {
    let clock = FakeClock::new();
    let now = clock.now();

    assert_eq!(clock.advance(Duration::MAX), Err(TimeOverflow));

    assert_eq!(clock.now(), now);
    assert_eq!(clock.wall_time(), UNIX_EPOCH);
}

#[test]
fn an_unreachable_deadline_stays_pending_without_disturbing_a_shorter_wait() {
    let last = last_whole_second();
    let clock = FakeClock::at(last);
    let service = clock.clone();
    let now = clock.now();
    let short = Duration::from_millis(1);
    let long = Duration::from_secs(1);
    let mut reachable = pin!(service.sleep_until(now + short));
    let mut unreachable = pin!(service.sleep_until(now + long));

    assert_eq!(poll_once(reachable.as_mut()), Poll::Pending);
    assert_eq!(poll_once(unreachable.as_mut()), Poll::Pending);
    assert_eq!(clock.advance(long), Err(TimeOverflow));
    assert_eq!(clock.now(), now);
    assert_eq!(clock.wall_time(), last);
    assert_eq!(poll_once(reachable.as_mut()), Poll::Pending);

    clock.advance(short).unwrap();
    assert_eq!(clock.now(), now + short);
    assert_eq!(clock.wall_time(), last + short);
    assert_eq!(poll_once(reachable), Poll::Ready(()));
    assert_eq!(poll_once(unreachable), Poll::Pending);
}

#[test]
fn a_wall_change_can_make_a_pending_deadline_unreachable() {
    let clock = FakeClock::new();
    let service = clock.clone();
    let step = Duration::from_secs(1);
    let mut wait = pin!(service.sleep_until(service.now() + step * 2));
    assert_eq!(poll_once(wait.as_mut()), Poll::Pending);

    clock.advance(step).unwrap();
    let now = service.now();
    let last = last_whole_second();
    clock.set_wall(last - step);
    let signal = poll_pending(wait.as_mut());

    clock.set_wall(last);
    assert!(signal.was_woken());
    assert_eq!(poll_once(wait.as_mut()), Poll::Pending);

    let mut short = pin!(service.sleep_until(now + Duration::from_millis(1)));
    let signal = poll_pending(short.as_mut());
    assert_eq!(clock.advance(step), Err(TimeOverflow));
    assert!(!signal.was_woken());
    assert_eq!(service.now(), now);
    assert_eq!(service.wall_time(), last);

    clock.advance(Duration::from_millis(1)).unwrap();
    assert_eq!(poll_once(short), Poll::Ready(()));
    assert_eq!(poll_once(wait.as_mut()), Poll::Pending);

    // Wall time set back gives the clock room to reach the deadline.
    clock.set_wall(UNIX_EPOCH);
    clock.advance(step).unwrap();
    assert_eq!(poll_once(wait), Poll::Ready(()));
}

#[test]
fn a_wait_checks_the_latest_readings_when_changes_coalesce() {
    let clock = FakeClock::new();
    let service = clock.clone();
    let step = Duration::from_secs(1);
    let mut wait = pin!(service.sleep_until(service.now() + step));
    assert_eq!(poll_once(wait.as_mut()), Poll::Pending);

    clock.set_wall(last_whole_second());
    clock.set_wall(UNIX_EPOCH);
    assert_eq!(poll_once(wait.as_mut()), Poll::Pending);

    clock.advance(step).unwrap();
    clock.set_wall(last_whole_second());
    assert_eq!(poll_once(wait), Poll::Ready(()));
}

#[test]
fn concurrent_advances_accumulate() {
    let clock = FakeClock::new();
    let now = clock.now();
    // Start the threads together so that their updates overlap.
    let barrier = Barrier::new(4);
    thread::scope(|scope| {
        for _ in 0..4 {
            let handle = clock.clone();
            let barrier = &barrier;
            scope.spawn(move || {
                barrier.wait();

                for _ in 0..10_000 {
                    handle.advance(Duration::from_secs(1)).unwrap();
                }
            });
        }
    });

    let elapsed = Duration::from_secs(40_000);
    assert_eq!(clock.now(), now + elapsed);
    assert_eq!(clock.wall_time(), UNIX_EPOCH + elapsed);
}

fn last_whole_second() -> SystemTime {
    let mut last = UNIX_EPOCH;
    for bit in (0..64).rev() {
        if let Some(next) = last.checked_add(Duration::from_secs(1_u64 << bit)) {
            last = next;
        }
    }

    last
}

fn poll_once<F: Future>(wait: F) -> Poll<F::Output> {
    pin!(wait).poll(&mut Context::from_waker(Waker::noop()))
}

#[track_caller]
fn poll_pending(wait: Pin<&mut impl Future<Output = ()>>) -> Arc<Signal> {
    let signal = Arc::new(Signal::default());
    let waker = Waker::from(signal.clone());
    assert_eq!(wait.poll(&mut Context::from_waker(&waker)), Poll::Pending);

    signal
}

#[derive(Default)]
struct Signal(AtomicBool);

impl Signal {
    fn was_woken(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::Relaxed);
    }
}
