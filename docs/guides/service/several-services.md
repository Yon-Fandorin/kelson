# Several services

[All guides](../README.md)

| When | Use |
| --- | --- |
| Both services can share a database, coordinate schema upgrades and trust each other with every message. | [One PostgreSQL journal](#share-a-postgresql-journal) |
| Each service owns its database and the receiver exposes an HTTP API. | [A local job and an HTTP request](#send-work-over-http) |

Kelson provides no connectors for RabbitMQ, Kafka or gRPC.

These examples use two binaries, Orders and Payments, with PostgreSQL 16 or
later. Enable `postgres` on `kelson-message` and use its `sqlx` export.
Have one deployment job run
`PgStore::migrate(&admin_pool).await?` once per database before either service
starts. Each binary opens its journal at startup with its own pool.

```rust
let mut app = Dispatcher::new(service);
app.journal(PgStore::open(pool.clone()).await?)?;
```

## Share a PostgreSQL journal

Point both pools at the same database. Both binaries must support the same
journal schema version, so plan upgrades together.

Put the message types in a crate both binaries use.

```rust
#[derive(Event, Serialize, Deserialize)]
#[event(topic = "order.placed")]
pub struct OrderPlaced(pub i64);

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "payment.charge")]
pub struct Charge(pub i64);
```

Register the handlers in each binary. Both services record the event. Only
Payments handles the command.

```rust
// Orders records the event.
app.subscribe::<OrderPlaced>("orders", Audit)?;

// Payments records the event and handles charges.
app.subscribe::<OrderPlaced>("payments", Ledger)?;
app.handle::<Charge>(Collect)?;
```

In each service, `let worker = app.worker().await?;` registers the subscriptions
in the journal. Run `worker.run()` alongside the service. Wait for both
registrations before Orders starts sending.

```rust
app.publish(OrderPlaced(id)).await?;
let job = app.send(Charge(id)).await?;
```

These calls commit separately. Repeating either creates new work. If clients
retry checkout, use `submit_once` (below) for one checkout command and stage
both messages in its handler with `cx.publish` and `cx.send`. Cleanup covers
the whole journal, so set the same retention in every service.

- **Events.** Each group gets one delivery. If both binaries use `handle`
  for the event, both default to `application`, even with different dispatcher
  names. They compete for one delivery. Use the same group only for replicas.
  Call `app.set_application_group("payments")?` before registering any handler,
  and before the service first runs, to give each service its own group.
  Otherwise commands with the same key also wait for each other.
- **Downtime.** Once registered, Payments catches up on restart. A new group
  gets no earlier events unless you call `replay` for a retained range.
- **Commands.** Orders needs no local handler. Without one, the journal must
  find exactly one group for the command topic and version. Otherwise the
  send fails with `Rejection::NoHandler`.
- **Versions.** Start at version 1. For an incompatible change, add a new
  type with the same topic and `version = 2`. A version 1 subscriber misses
  version 2 events. Register both versions before switching producers. Keep
  the old handlers until they finish the old work.

## Send work over HTTP

Give each service its own journal and worker. In Orders, define a durable
`NotifyPayments(i64)` command. Register its handler with a shared `reqwest`
client (enable `json`) and the Payments URL.

```rust
let client = reqwest::Client::builder()
    .timeout(Duration::from_secs(3))
    .redirect(reqwest::redirect::Policy::none())
    .build().map_err(|_| Error::from_kind(Kind::FailedPrecondition))?;
app.handle::<NotifyPayments>(Forward { client, url })?;
```

Save the order and the command in the same transaction. Roll back on error.

```rust
let mut tx = pool.begin().await?;
sqlx::query("INSERT INTO orders(id) VALUES ($1)")
    .bind(id).execute(&mut *tx).await?;
app.send_in(&mut tx, NotifyPayments(id)).await?;
tx.commit().await?;
```

In `Forward`, post the order ID as JSON. The command ID stays the same
across retries, even after a restart.

```rust
let response = self.client.post(&self.url)
    .header("Idempotency-Key", cx.meta().id.to_string())
    .json(&id).send().await
    .map_err(|_| Error::from_kind(Kind::Unavailable).context("payments is unreachable"))?;
let status = response.status();
if status.is_success() {
    Ok(())
} else if status.is_server_error() || status == 429 {
    Err(Error::from_kind(Kind::Unavailable).context(status))
} else {
    Err(Error::from_kind(Kind::FailedPrecondition).context(status))
}
```

The worker retries connection failures, timeouts, 5xx and 429 with backoff
up to the retry limit. Other 4xx responses stop retries.

A refused request or the last failed retry leaves the command `Dead` in
Orders, and nothing sends it again. Alert on `kelson.delivery.dead` warnings.
Fix the cause and call `app.retry_dead("application", id).await?` within 30
days, using your group name if you set one. Once retries have run out, each
call makes one attempt. A failed retry starts another 30 days. Check the
charge in Payments before retrying. See
[Handle failures](jobs.md#handle-failures).

In Payments, register the `Charge` handler as above. Authenticate the caller
before queueing the charge. In the HTTP route, parse `Idempotency-Key` as
a UUID or return 400. Use the key to queue `Charge` once. The fingerprint
binds the key to the order ID (`i64`).

```rust
let sub = Submission::new("orders.charge", key.to_string())
    .fingerprint(id.to_be_bytes().to_vec());
let outcome = app.submit_once(Charge(id), sub).await;
match outcome {
    Ok(Submitted::Inserted(_) | Submitted::Existing(_)) => StatusCode::ACCEPTED,
    Err(e) if e.kind() == Kind::AlreadyExists => StatusCode::CONFLICT,
    _ => StatusCode::SERVICE_UNAVAILABLE,
}
```

A 202 response confirms that Payments accepted the job. The charge can
still fail, so watch for dead jobs in Payments too. If the reply is lost,
Payments can return 202 again without queueing a second job as long as it
keeps the original.

Payments keeps completed jobs for one day by default. The delays alone
for the 25 default retries in Orders can add up to nearly three days.
`send_in` sets no expiry here. Queueing, processing and downtime can push
even an automatic retry past the 35 days used in this example. Set the
same retention on every Payments worker.

```rust
let keep = Duration::from_hours(24 * 35);
let worker = app.worker().await?.retention(Retention::new(keep, keep));
```

After cleanup, an automatic or manual retry can create a new charge job.
In both setups, keep a durable charge record keyed by order ID and check
it before charging again. Use `cx.tx().await?` for local writes that must
commit with job completion. Give the payment provider the same order-based
idempotency key on every attempt.

See [Background jobs](jobs.md) for worker setup and
[Logs, traces and metrics](telemetry.md) for monitoring.
