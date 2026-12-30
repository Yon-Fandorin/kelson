# kelson-time

Use `Clock` for deadlines and wall time in async Rust services. Pass a
`SystemClock` in production and a `testkit::FakeClock` in tests. A service
can also store an `Arc<dyn Clock>`. The crate depends only on Tokio.

For this example, add these dependencies to `Cargo.toml`. You need Rust 1.101 or later.

```toml
[dependencies]
kelson-time = "0.1"
tokio = { version = "1", features = ["macros", "rt", "time"] }
```

```rust
use std::time::Duration;

use kelson_time::{Clock, SystemClock};

async fn wait_before_retry(clock: &dyn Clock) {
    clock.sleep(Duration::from_millis(10)).await;
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    wait_before_retry(&SystemClock).await;
}
```

`SystemClock` waits on Tokio's timer. If you build your own runtime, enable
its time driver and keep the runtime running until the wait ends.

## Control time in tests

The optional `testkit` feature provides `kelson_time::testkit::FakeClock`.
It is off by default. Enable it for tests in `Cargo.toml`.

```toml
[dev-dependencies]
kelson-time = { version = "0.1", features = ["testkit"] }
```

Put this test in `tests/clock.rs`. Changing wall time leaves the monotonic
clock alone. Calling `advance` moves both clocks and wakes waiting tasks.

```rust,test_harness
use std::time::{Duration, UNIX_EPOCH};

use kelson_time::{Clock, TimeOverflow, testkit::FakeClock};

#[test]
fn changing_wall_time_preserves_deadlines() -> Result<(), TimeOverflow> {
    let clock = FakeClock::new();
    let start = clock.now();
    clock.set_wall(UNIX_EPOCH + Duration::from_secs(60));
    assert_eq!(clock.now(), start);

    let step = Duration::from_secs(1);
    clock.advance(step)?;
    assert_eq!(clock.now(), start + step);
    assert_eq!(clock.wall_time(), UNIX_EPOCH + Duration::from_secs(61));

    Ok(())
}
```

## Documentation

- [API documentation](https://docs.rs/kelson-time)
- [Clocks and deadlines guide](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/time.md)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
