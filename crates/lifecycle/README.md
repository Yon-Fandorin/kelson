# kelson-lifecycle

Control when a service accepts work and how long it waits for tasks to finish.
Each unit of work holds a permit. Shutdown stops issuing permits and waits for
workers to release the ones they hold. The default timeout is 30 seconds.

For this example, add these dependencies to `Cargo.toml`. You need Rust 1.101 or later.

```toml
[dependencies]
kelson-lifecycle = "0.1"
tokio = { version = "1", features = ["macros", "rt", "time"] }
```

```rust
use kelson_lifecycle::{DrainOutcome, Lifecycle, Shutdown, SystemClock};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut service = Lifecycle::new();
    let handle = service.handle();
    service.mark_ready();

    let permit = handle.try_admit().ok_or("service unavailable")?;
    let worker = permit.spawn(async move {
        handle.closed().await;
    });

    let outcome = service.shutdown(&SystemClock, Shutdown::default()).await;
    worker.await?;
    assert_eq!(outcome?, DrainOutcome::Drained);

    Ok(())
}
```

Call `shutdown` when your application receives a shutdown signal. The `signal`
feature adds `Signals`, which waits for one on Unix and Windows. Workers can
start cleanup when `Handle::closed` resolves. If the drain times out,
`Handle::stopped` signals cancellation to tasks that still hold permits.
A task that ignores cancellation keeps running.

To cap concurrent work, call `Handle::limited` once and share the returned
`ConcurrencyLimit` across handlers. Each clone draws from the same set of slots.
Use `limit.try_admit()` for an immediate decision or `limit.admit().await` to
wait for a slot. Both return a permit you can use to spawn the task.

## Documentation

- [API documentation](https://docs.rs/kelson-lifecycle)
- [Service shutdown and concurrency limits](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/lifecycle.md)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
