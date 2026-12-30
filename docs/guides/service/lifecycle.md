# Service shutdown and concurrency limits

[All guides](../README.md)

## Shut down a service

Use Rust 1.101 or later. Run `cargo new --bin listener` and add these lines
under `[dependencies]` in `listener/Cargo.toml`.

```toml
kelson-lifecycle = { version = "0.1", features = ["signal"] }
tokio = { version = "1", features = ["macros", "rt", "time"] }
```

Replace `listener/src/main.rs` with this code. It waits for a shutdown signal
and gives the worker no time to finish so you can see cancellation immediately.

```rust
use std::time::Duration;

use kelson_lifecycle::{DrainOutcome, Lifecycle, Shutdown, Signals, SystemClock};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Listen before startup work, so that an early signal is not lost.
    let mut signals = Signals::listen()?;
    let mut service = Lifecycle::new();
    let handle = service.handle();
    service.mark_ready();

    let permit = handle.try_admit().ok_or("service unavailable")?;
    let worker = permit.spawn(async move {
        handle.stopped().await;
        println!("worker received cancellation");
    });

    println!("waiting for Ctrl+C");
    signals.next().await;

    let options = Shutdown::new(Duration::ZERO, Duration::ZERO);
    tokio::select! {
        outcome = service.shutdown(&SystemClock, options) => {
            assert_eq!(outcome?, DrainOutcome::TimedOut { in_flight: 1 });
        }
        // A second signal drops the shutdown future, which requests cancellation.
        () = signals.next() => {}
    }
    worker.await?;

    Ok(())
}
```

Run `cargo run` in `listener` and press Ctrl+C. It prints
`worker received cancellation`. With the default timeout, this worker would hold
its permit for 30 seconds waiting for cancellation, unless you press Ctrl+C
again. Start cleanup on `handle.closed().await` as in the
[graceful shutdown example](../../../crates/lifecycle/src/lib.rs).

Keep a `Lifecycle` in the service and pass a cloned `Handle` to each listener.
Call `mark_ready()` when startup finishes. Use `handle.in_flight()` to see how
many permits are held. To decide whether to accept a request, call
`handle.try_admit()`. Reject the request if it returns `None`. Use
`permit.spawn(work)` to keep the permit until the task finishes, even if the
client disconnects. Dropping the returned `JoinHandle` leaves the task running.

In a service, wait for the first shutdown signal, then await
`service.shutdown(&SystemClock, Shutdown::default())`. `Signals` listens for
SIGINT and SIGTERM on Unix and for Ctrl+C and Ctrl+Break on Windows. Once it
listens, these no longer end the process by themselves, so keep awaiting `next`
if a second signal should stop the service. Repeated signals of the same kind
count as one until `next` takes the first, however far apart they arrive. On
Unix, dropping the listeners does not restore the default action. On Windows,
Tokio passes an event to the next handler when no listener for that event
remains.
By default, the service stops accepting work immediately and waits up to 30
seconds for permits to drop. Use `Shutdown::new(delay, timeout)` to give a load
balancer time to remove the service. Readiness turns off on the first poll of
`shutdown`, but admission stays open during the delay. The drain budget starts
as the controller closes admission.

A gRPC health reporter can await `handle.draining()` to publish `NOT_SERVING`
when the delay starts. At the end of the delay, `handle.closed()` wakes
listeners so they can stop accepting work. With no delay, both wake together.

When the timer expires, the controller counts the permits still held.
If the last permit has already been released, shutdown returns
`Ok(DrainOutcome::Drained)`. Otherwise, the controller requests cancellation
and returns `Ok(DrainOutcome::TimedOut { in_flight })`. The count is at
least one. Workers can await `handle.stopped()` as in the example, or
`permit.cancelled()` if they hold the permit directly.

Dropping the shutdown future or receiving `Err(TimeOverflow)` also closes
admission and requests cancellation. Join workers separately if you need to
wait for cleanup.
To accept work again, create a new `Lifecycle` and give listeners new handles.

## Limit concurrent work

Use `handle.limited(max)` to share a limit across callers.
To try a limit of one export at a time, replace `listener/src/main.rs`
with this code and run `cargo run` again.

```rust
use std::{num::NonZeroUsize, time::Duration};

use kelson_lifecycle::{AdmitError, Lifecycle};
use tokio::time::timeout;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut service = Lifecycle::new();
    let limit = service.handle().limited(NonZeroUsize::MIN);
    let peer = limit.clone();
    service.mark_ready();

    let permit = limit.try_admit()?;
    assert_eq!(peer.try_admit().unwrap_err(), AdmitError::AtCapacity);

    let first = permit.spawn(async { 1 });
    let permit = timeout(Duration::from_secs(2), peer.admit()).await??;
    let second = permit.spawn(async { 2 });
    let drain = service.quiesce();
    assert_eq!(peer.try_admit().unwrap_err(), AdmitError::Inactive);
    drain.wait().await;
    assert_eq!(first.await? + second.await?, 3);

    Ok(())
}
```

The program exits silently if all checks pass. To allow four exports at
once, pass a `NonZeroUsize` of four at startup and give each export handler
a clone of the resulting `ConcurrencyLimit`. Each call to `limited` creates an
independent limit, so creating one per request would give each request four
slots. A limit above Tokio's `Semaphore::MAX_PERMITS` counts as that maximum.

Call `limit.try_admit()` for an immediate decision. If every slot is in use, the call
returns `AdmitError::AtCapacity` while the service is ready or in the shutdown delay.
You can reject that export and keep listening. During startup or after
admission closes, the same call returns `AdmitError::Inactive` even if every
slot is in use. During startup you can wait for `handle.started()` and try again.
Once admission closes for shutdown, it stays closed. Both the delay and the
closed part of shutdown report `Phase::Draining`, so checking the phase alone
cannot tell you whether work can enter.

Call `limit.admit().await` to wait for a slot in the same limit. Waiters get
slots in queue order. If admission closes, they receive `AdmitError::Inactive`
immediately. To bound the wait, use `tokio::time::timeout` as in the example.
A timeout gives up the caller's place in the queue and frees any reserved slot.

Use `permit.spawn(export)` to hold the slot until the export finishes, panics
or is aborted. The task frees the slot before it leaves the drain. The drain
waits for admitted work, including ordinary permits from `handle.try_admit()`.
Callers waiting for a slot do not delay shutdown.
