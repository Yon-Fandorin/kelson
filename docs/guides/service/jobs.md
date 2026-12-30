# Background jobs

[All guides](../README.md)

Start with the [report service](app.md#serve-http-and-process-jobs). It defines
`BuildReport`, registers `Reports` on a dispatcher called `jobs` and runs a
worker alongside HTTP. For a worker without `App`, see
[`kelson-message`](../../../crates/message/README.md).
For a direct reply in the same process, derive
[`Request`](../../../crates/message/tests/application/requests.rs) and use
`jobs.call(request).await?` or `cx.call_stream(...)`.

## Choose where to keep jobs

The example keeps jobs in memory. Use it for work you can lose on exit,
such as refreshing a cache. To resume unfinished reports after a restart,
enable `kelson-message/sqlite`. Add this before `jobs.handle` in `run_with`.

```rust
jobs.journal(kelson_message::SqliteStore::open("state/jobs").await?)?;
```

Use a private directory on persistent local storage. Only one dispatcher can open
it at a time. Finish setup before cloning the dispatcher or sending work.
To keep a particular command in memory even with a journal, add
`durable = false` to its `#[command(...)]` attribute.

The writer checks free space on the `data` volume once a second. New
submissions pause below the smaller of 1 GiB and 5% of the volume. They
resume at twice that threshold. To change it, use
`SqliteOptions::default().min_free_bytes(bytes).open(dir).await?`.
Keep external reads short. A long read can prevent checkpoints from
finishing and let the write-ahead log grow.

## Send, schedule and cancel

Try this once between `jobs.handle` and `jobs.worker()` with no other workers
running. That gives you time to cancel the first report.

```rust
use kelson_message::{CancelDecision, Status};

let id = jobs.send(BuildReport { month: 5 }).await?;
assert_eq!(jobs.status(id).await?, Some(Status::Pending));
assert_eq!(jobs.cancel(id).await?, CancelDecision::Cancelled);
assert_eq!(jobs.status(id).await?, Some(Status::Cancelled));

let delay = std::time::Duration::from_secs(5);
let later = jobs.send_after(BuildReport { month: 6 }, delay).await?;
println!("Scheduled report {later}");
```

The worker can start the second report after five seconds. Remove this
block after the trial. [An HTTP handler](../http/service.md#queue-a-job-from-a-handler)
can return the ID as soon as the dispatcher accepts a job.

With a live worker, cancellation can return `Requested` or `AlreadyRequested`.
A journal handler can wait on `cx.cancelled()`, clean up and return
`Error::from_kind(Kind::Cancelled)`. An explicit cancellation then ends the
job as `Cancelled`. If the service stopped and nobody cancelled the job,
it stays pending for the next worker. Returning `Ok` still marks it
`Succeeded`. The memory queue can drop a cancelled handler as soon as it
yields.

`TooLate` means cancellation can no longer stop the job. A memory job
may still be waiting for the journal to confirm its follow-up messages.
A status lookup returns `None` for an unknown ID or one the queue has
forgotten.

## Handle failures

To allow two retries after the first attempt, change the attribute on
`BuildReport`. The month key keeps reports for the same month in order.

```rust
#[command(topic = "report.build", key = month, retry(max = 2))]
```

An error such as `Kind::Unavailable` puts the job in `Status::Failed` while
it waits for a retry. A permanent error such as `Kind::InvalidArgument` or
the last failed attempt leaves it `Status::Dead`.

With a journal, list the first page of dead jobs in the default group.
Inspect `last_error` privately as it can contain sensitive data.

```rust
use kelson_message::{JobQuery, Status};

let dead = jobs.jobs(JobQuery::new("application").status(Status::Dead)).await?;
for job in dead {
    println!("{} {} attempt {}", job.id, job.topic, job.attempt);
}
```

After fixing the cause, call `jobs.retry_dead("application", id).await?`
with the chosen ID. See [job metrics and alerts](telemetry.md#measure-the-job-backlog).

## Notify subscribers

Publish an event when a report is ready. Add this next to `BuildReport`.

```rust
#[derive(kelson_message::Event, Serialize, Deserialize)]
#[event(topic = "report.built")]
struct ReportBuilt {
    month: u8,
}

struct Audit;

impl Handler<ReportBuilt> for Audit {
    async fn handle(&self, _cx: &mut Cx, event: ReportBuilt) -> kelson_message::Result<()> {
        println!("Report ready for month {}", event.month);
        Ok(())
    }
}
```

In `Reports::handle`, rename `_cx` to `cx` and replace `Ok(())` with
`cx.publish(ReportBuilt { month: job.month })`. Register the subscriber
beside the command handler, before the first send.

```rust
jobs.subscribe::<ReportBuilt>("audit", Audit)?;
```

Each subscribed group gets its own delivery. With a journal, the worker
commits the durable event and the successful command together. A new group
receives events published after registration.

## Share a PostgreSQL journal

For several servers, switch the `kelson-message` feature to `postgres`.
Follow the [migration and pool setup](../../../crates/message/README.md#postgresql),
then replace the SQLite line with this one, using your `sqlx::PgPool`.

```rust
jobs.journal(kelson_message::PgStore::open(pool.clone()).await?)?;
```

Workers in the same group share deliveries. Start a worker to register its
routes before a server without handlers sends jobs. PostgreSQL checks due
times against its own clock. Keep server clocks in sync. For the delay
before another server sees a cancellation or takes over a job, see
[worker leases](../../../crates/message/README.md#postgresql).

## Run a job every hour

To refresh the May report every hour, put this after starting the worker
in `run_with`. Each server checks the current hour once a minute, starting
immediately. Use either journal and add `tracing = "0.1"` for the warning.

```rust
use std::time::{Duration, UNIX_EPOCH};

use kelson_message::Submission;

let scheduler = jobs.clone();
let service = cx.lifecycle().clone();
cx.spawn("reports", async move {
    let mut ticks = tokio::time::interval(Duration::from_secs(60));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            () = service.closed() => return Ok::<_, kelson::TaskError>(()),
            _ = ticks.tick() => {}
        }
        let hour = scheduler.wall_time().duration_since(UNIX_EPOCH)?.as_secs() / 3600;
        let key = Submission::new("report.may", hour.to_string());
        if let Err(error) = scheduler.submit_once(BuildReport { month: 5 }, key).await {
            tracing::warn!(%error, "could not queue the report");
        }
    }
});
```

The scope identifies the report and the key identifies the UTC hour. The
first submission returns `Submitted::Inserted(id)`. While the journal keeps
the original, the same pair returns `Submitted::Existing(id)` on every server
sharing that journal. Call `id()` on either result to get the command ID.
Delivery is still at least once. If an external service accepts an
idempotency key, give it the command ID on every attempt.

The journal drops completed originals after a day by default. For a longer
period, such as a week, raise `Worker::retention` above it. A cancelled or
dead run still uses up its hour.

If all servers stop, the next start checks only the current hour. It skips
hours missed entirely. Jobs already in the journal survive the stop.

## Test without a running worker

Enable `testkit` for tests with this line under `[dev-dependencies]`.

```toml
kelson-message = { version = "0.1", features = ["testkit"] }
```

Put this test beside the handlers and run `cargo test`. It uses the real
report handler and a synchronous stub for the subscriber.

```rust
#[tokio::test]
async fn report_notifies_audit() -> kelson_message::Result<()> {
    use kelson_message::{Status, testkit::handler_fn};

    let mut jobs = Dispatcher::new("jobs");
    let log = jobs.record_history()?;
    jobs.handle::<BuildReport>(Reports)?;
    jobs.subscribe::<ReportBuilt>("audit", handler_fn(|_, event: ReportBuilt| {
        assert_eq!(event.month, 5);
        Ok(())
    }))?;

    jobs.send(BuildReport { month: 5 }).await?;
    jobs.drain().await?;
    assert_eq!(log.entries()[1].decode::<ReportBuilt>()?.month, 5);
    let attempts = log.deliveries();
    assert_eq!(attempts.len(), 2);
    assert!(attempts.iter().all(|a| a.status == Status::Succeeded));

    Ok(())
}
```

`drain` runs available work and its follow-ups. It returns without waiting
for future schedules or retries. Keep the unbounded history in tests.

### Test a retry

Add this line under `[dev-dependencies]` to control the dispatcher's clock.

```toml
kelson-time = { version = "0.1", features = ["testkit"] }
```

This test uses a stub that fails on the first attempt. Advance the
[fake clock](time.md#test-a-deadline) by the delay the dispatcher chose,
then call `drain()` again.

```rust
#[tokio::test]
async fn retries_a_failed_report() -> kelson_message::Result<()> {
    use kelson_message::{Error, Kind, Status, testkit::handler_fn};
    use kelson_time::testkit::FakeClock;

    let clock = FakeClock::new();
    let mut jobs = Dispatcher::with_clock("reports", clock.clone());
    jobs.handle::<BuildReport>(handler_fn(|cx, _| {
        if cx.meta().attempt == 1 {
            return Err(Error::from_kind(Kind::Unavailable));
        }

        Ok(())
    }))?;

    jobs.send(BuildReport { month: 5 }).await?;
    let first = jobs.drain().await?;
    assert_eq!(first[0].status, Status::Failed);
    assert!(jobs.drain().await?.is_empty());

    clock.advance(first[0].delay.expect("retry scheduled"))?;
    assert_eq!(jobs.drain().await?[0].status, Status::Succeeded);

    Ok(())
}
```
