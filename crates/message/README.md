# kelson-message

Send typed commands to a worker, publish events to subscribers and call request
handlers directly. Install the crate and its example dependencies with Cargo.

```sh
cargo add kelson-message --features sqlite
cargo add serde --features derive
cargo add tokio --features macros,rt,sync,time
```

Use Tokio with its time driver enabled. This in-memory service requests shutdown
after one report. In a server, wait for the server's shutdown signal instead of
the notification from the handler. Until `mark_ready()`, sends are rejected and
the worker waits.

```rust
use std::sync::Arc;

use kelson_message::{Command, Cx, Dispatcher, Error, Handler, Result, Status, lifecycle::Lifecycle};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.build", key = month, retry(max = 3))]
struct BuildReport {
    month: u8,
}

struct Reports(Arc<Notify>);

impl Handler<BuildReport> for Reports {
    async fn handle(&self, _cx: &mut Cx, job: BuildReport) -> Result<()> {
        assert_eq!(job.month, 5);
        self.0.notify_one();
        Ok(())
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let finished = Arc::new(Notify::new());
    let mut service = Lifecycle::new();
    let mut app = Dispatcher::new("jobs");
    app.lifecycle(service.handle())?;
    app.handle::<BuildReport>(Reports(finished.clone()))?;
    service.mark_ready();

    let id = app.send(BuildReport { month: 5 }).await?;
    let worker = app.worker().await?;
    let shutdown = async {
        finished.notified().await;
        service.quiesce().wait().await;
        Ok::<_, Error>(())
    };
    tokio::try_join!(worker.run(), shutdown)?;
    assert_eq!(app.status(id).await?, Some(Status::Succeeded));
    Ok(())
}
```

- **Storage.** Before the first send, attach a journal with
  `app.journal(kelson_message::SqliteStore::open("state/jobs").await?)?;`.
  One dispatcher owns the journal. Clone that dispatcher to share it.
  Delivery is at least once, so make external effects idempotent.
- **Retries.** The example allows three retries after the first attempt.
  Use `app.set_policy::<BuildReport>(policy)?` before registration to change
  the backoff, timeout or treatment of a failed key.
- **Tests.** Call `let log = app.record_history()?;` during setup. Inspect
  `log.entries()` and `log.deliveries()` after `app.drain().await?`.
  With the `testkit` feature, `testkit::handler_fn` turns a closure into a stub
  handler.
- **Shutdown.** Request shutdown and wait for the worker to finish running
  handlers. Memory work that has yet to start disappears on exit, including
  follow-up commands. Keep work durable if it must survive shutdown.

## PostgreSQL

Run `cargo add kelson-message --features postgres` and import `kelson_message::sqlx`.
To enable TLS with rustls, run
`cargo add sqlx@0.9 --no-default-features --features tls-rustls-ring`.
Deploy with `PgStore::migrate(&admin_pool).await?` on PostgreSQL 16 or later.
Start the worker first to register its commands. A web server can then use
`open` and `place` without handlers. A missing destination gives `Rejection::NoHandler`.
Topic and group names must fit in 1,024 bytes and contain no NUL, and ordering keys
can contain up to 2,048 bytes including NUL.

The example uses `orders(id bigint PRIMARY KEY, processed boolean)`.
Omit the `cfg` guard if your app always uses PostgreSQL.

```rust,no_run
#[cfg(feature = "postgres")]
mod orders {
    use kelson_message::{Command, CommandId, Cx, Dispatcher, Event, Handler, PgStore, Result, sqlx};
    use serde::{Deserialize, Serialize};

    #[derive(Command, Serialize, Deserialize)]
    #[command(topic = "order.process")]
    struct Process(i64);

    #[derive(Event, Serialize, Deserialize)]
    #[event(topic = "order.processed")]
    struct Processed(i64);

    pub async fn open(pool: &sqlx::PgPool) -> Result<Dispatcher> {
        let mut app = Dispatcher::new("shop");
        app.journal(PgStore::open(pool.clone()).await?)?;
        Ok(app)
    }

    pub async fn place(app: &Dispatcher, pool: &sqlx::PgPool, id: i64) -> Result<CommandId> {
        let mut tx = pool.begin().await?;
        sqlx::query("INSERT INTO orders (id, processed) VALUES ($1, false)")
            .bind(id).execute(&mut *tx).await?;
        let job = app.send_in(&mut tx, Process(id)).await?;
        tx.commit().await?;
        Ok(job)
    }

    struct Checkout;

    impl Handler<Process> for Checkout {
        async fn handle(&self, cx: &mut Cx, Process(id): Process) -> Result<()> {
            sqlx::query("UPDATE orders SET processed = true WHERE id = $1 RETURNING id")
                .bind(id).fetch_one(cx.tx().await?).await?;
            cx.publish(Processed(id))
        }
    }

    pub async fn run(pool: &sqlx::PgPool) -> Result<()> {
        let mut app = open(pool).await?;
        app.handle::<Process>(Checkout)?;
        app.worker().await?.concurrency(6).run().await
    }
}
```

Use `READ COMMITTED`. Call `send_in`, `publish_in` or `cx.write_in(&mut tx)` just
before commit to limit lock waits. IDs are provisional until commit. Roll back
on error and retry the whole transaction on deadlock. Register with
`app.worker().await?` before taking the last pool connection.

Finish slow calls before `cx.tx()`. Share SQL helpers that take `&mut PgConnection`.
For a savepoint, import `sqlx::Connection` and use `cx.tx().await?.begin().await?`.
Only the lease holder can commit the work, durable outputs and completion together.
Errors and snoozes roll back the work. The journal records failures separately.
Use idempotency keys for external effects that can repeat after a lost lease.

A worker holds each job on a 60-second lease. If the server dies, another worker
can take over when the lease expires. The worker checks for cancellations from
other servers when it renews the lease, about every 20 seconds.

Each `cx.tx()` handler borrows one pool slot. Leave room for other requests and
nested calls. An abandoned query holds its slot until it ends. Set `lock_timeout`
or `statement_timeout` for handlers that may block. Each `PgStore` can open two
additional connections for journal operations.

To stop after one failure or interruption, use `DeliveryPolicy::default()`
with `.max_retries(0).max_interruptions(std::num::NonZeroU32::new(1))`.
Set the policy before registering the handler.

Remove the handler on every server before `remove_subscription`. Any remaining
handler misses new messages until restart. Split large replays into ranges.

## Documentation

- [API documentation](https://docs.rs/kelson-message)
- [Background jobs guide](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/jobs.md)
- [Several services guide](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/several-services.md)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
