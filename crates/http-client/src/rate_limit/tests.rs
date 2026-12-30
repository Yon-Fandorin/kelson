use std::{pin::Pin, sync::TryLockError, time::SystemTime};

use kelson_time::testkit::FakeClock;

use super::*;

#[test]
fn the_start_time_is_read_while_all_limits_are_locked() {
    struct CheckingClock<'a>(&'a [RateLimit]);

    impl Clock for CheckingClock<'_> {
        fn now(&self) -> Instant {
            for limit in self.0 {
                assert!(matches!(
                    limit.shared.starts.try_lock(),
                    Err(TryLockError::WouldBlock)
                ));
            }
            Instant::now()
        }

        fn wall_time(&self) -> SystemTime {
            SystemTime::now()
        }

        fn sleep_until(&self, _: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
            Box::pin(future::pending())
        }
    }

    let shared = [
        RateLimit::new(1, Duration::from_secs(1)),
        RateLimit::new(2, Duration::from_secs(1)),
    ];
    let limits = Limits::new(&shared, vec![]);
    assert!(limits.try_start(&CheckingClock(&shared)));
}

#[tokio::test]
async fn a_window_beyond_the_clock_range_stays_full() {
    let clock = FakeClock::new();
    let limits = Limits::new(&[], vec![RateLimit::new(1, Duration::MAX)]);
    assert!(limits.try_start(&clock));
    clock.advance(Duration::from_secs(1)).unwrap();
    assert!(!limits.try_start(&clock));

    tokio::select! {
        biased;
        _ = limits.wait_if_full(&clock) => panic!("the full window allowed another request"),
        () = future::ready(()) => {},
    }
}
