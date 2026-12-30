# Clocks and deadlines

[All guides](../README.md)

## Test a deadline

Use Rust 1.101 or later. Run `cargo new --bin retry` and replace the empty
`[dependencies]` section in `retry/Cargo.toml` with these two sections.
Enable `testkit` on the dev-dependency so tests can control the clock.

```toml
[dependencies]
kelson-time = "0.1"
tokio = { version = "1", features = ["macros", "rt", "time"] }

[dev-dependencies]
kelson-time = { version = "0.1", features = ["testkit"] }
```

Replace `retry/src/main.rs` with this code. `sleep` sets the deadline when you
call it, before anything polls the future. The test can then move time forward
even if the wait has yet to start.

```rust
use std::time::Duration;

use kelson_time::{Clock, SystemClock};

fn wait_for_retry(clock: &impl Clock) -> impl Future<Output = ()> {
    clock.sleep(Duration::from_millis(10))
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    wait_for_retry(&SystemClock).await;
}

#[test]
fn retry_deadline() -> Result<(), kelson_time::TimeOverflow> {
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use kelson_time::testkit::FakeClock;

    let clock = FakeClock::new();
    let service = clock.clone();
    let mut wait = pin!(wait_for_retry(&service));
    let mut context = Context::from_waker(Waker::noop());

    clock.advance(Duration::from_millis(9))?;
    assert_eq!(wait.as_mut().poll(&mut context), Poll::Pending);
    clock.set_wall(clock.wall_time() + Duration::from_secs(60));
    assert_eq!(wait.as_mut().poll(&mut context), Poll::Pending);
    clock.advance(Duration::from_millis(1))?;
    assert_eq!(wait.poll(&mut context), Poll::Ready(()));

    Ok(())
}
```

In `retry`, run `cargo run` for a real 10 ms wait and `cargo test` for the same
deadline under manual control. The test polls the future itself. If you spawn a
task instead, wait for it to set its deadline before advancing the clock, then
await the task to see its result.

For `SystemClock`, enable Tokio's time driver and keep the runtime that
registered the timer running until the wait ends. Both clocks expose
`now()` for deadlines and `wall_time()` for timestamps. `sleep` takes a
`Duration` from `now()`, and `sleep_until` takes an `Instant` of the same clock.

For an expiry timestamp, call `clock.deadline_at(expires_at)`. Pass the
returned `Instant` to `sleep_until`. A past timestamp gives you the current
instant. The call returns `None` if the deadline is out of range. Later wall
clock changes won't move the deadline.

Neither wait returns an error. A wait for a deadline that the clock never
reaches does not end, so a faulty clock can leave the workers and the shutdown
that wait on it stopped. A `sleep` too long to add to `now()` does not end
either. To validate a delay, reject `None` from `clock.now().checked_add(delay)`
and pass the returned deadline to `sleep_until`. Calling `sleep(delay)` would
read the clock again.

If `FakeClock::advance` fails, neither reading changes. You can try a smaller
step or start the clock at an earlier wall time.

## Simulate a wall clock change

In the test, `set_wall` moves wall time a minute ahead. The last millisecond
of the monotonic wait still has to pass. All clones see the new wall time.
Setting the same time preserves partial ticks and leaves sleepers undisturbed.

A wait finishes once `now()` has reached or passed its deadline, whatever the
wall clock reads. Near the end of the wall clock's range, `advance` fails and a
later deadline stays out of reach.

`FakeClock::at` and `set_wall` accept times before the Unix epoch.

## Swap the clock of an app

A type parameter for the clock spreads to every type that holds the service.
Store an `Arc<dyn Clock>` instead. Put this code in
`retry/tests/billing.rs` and run `cargo test --test billing`. A service passes
`Arc::new(SystemClock)` where the test passes a `FakeClock`.

```rust
use std::{
    pin::pin,
    sync::Arc,
    task::{Context, Poll, Waker},
    time::Duration,
};

use kelson_time::{Clock, TimeOverflow, testkit::FakeClock};

#[derive(Clone, Debug)]
struct Billing {
    clock: Arc<dyn Clock>,
}

impl Billing {
    async fn grace_period(&self) {
        self.clock.sleep(Duration::from_hours(1)).await;
    }
}

#[test]
fn the_grace_period_takes_an_hour() -> Result<(), TimeOverflow> {
    let clock = FakeClock::new();
    let billing = Billing {
        clock: Arc::new(clock.clone()),
    };
    let mut wait = pin!(billing.grace_period());
    let mut context = Context::from_waker(Waker::noop());

    assert_eq!(wait.as_mut().poll(&mut context), Poll::Pending);
    clock.advance(Duration::from_hours(1))?;
    assert_eq!(billing.clock.wall_time(), clock.wall_time());
    assert_eq!(wait.poll(&mut context), Poll::Ready(()));

    Ok(())
}
```
