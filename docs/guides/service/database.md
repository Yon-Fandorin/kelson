# Use PostgreSQL with SQLx

[All guides](../README.md)

This axum service counts orders. It connects to PostgreSQL and runs
pending migrations before it accepts requests.

## Start one server

Add these dependencies to your binary project's `Cargo.toml`.

```toml
kelson = { version = "0.1", features = ["http"] }
kelson-error = { version = "0.1", features = ["sqlx"] }
sqlx = { version = "0.9", default-features = false, features = ["runtime-tokio", "postgres", "macros", "migrate"] }
tokio = { version = "1", features = ["macros", "rt", "net"] }
```

Use an empty local database. Put the connection URL, including the password,
in a [secret file](config.md#keep-secrets-out-of-the-settings-file) named
`shop-db-url` next to the project directory. Read it in `kelson.toml`.

```toml
[db]
url = "${file:../shop-db-url}"
```

Create `migrations/1_orders.sql`.

```sql
CREATE TABLE orders (id bigint PRIMARY KEY, processed boolean);
```

SQLx embeds the migrations in the binary. Add `build.rs` beside `Cargo.toml`
so Cargo [picks up new files](https://docs.rs/sqlx/0.9.0/sqlx/macro.migrate.html#triggering-recompilation-on-migration-changes).

```rust
fn main() {
    println!("cargo::rerun-if-changed=migrations");
}
```

Put this in `src/main.rs`.

```rust
use std::time::Duration;

use kelson::{
    App, RunError,
    config::{SecretString, serde::Deserialize, validator::Validate},
    http::{Http, axum::{Router, extract::State, routing::get}},
};
use kelson_error::Context;
use sqlx::{PgPool, postgres::PgPoolOptions};
use tokio::net::TcpListener;

#[derive(Deserialize, Validate)]
#[serde(crate = "kelson::config::serde")]
#[validate(crate = "kelson::config::validator")]
struct Database {
    url: SecretString,
}

async fn orders(State(pool): State<PgPool>) -> kelson_error::Result<String> {
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM orders")
        .fetch_one(&pool)
        .await
        .context("counting orders")?;
    Ok(count.to_string())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    App::new("shop")
        .config_section::<Database>("db")
        .run_prepared(
            |cx| async move {
                let db = cx.config::<Database>()?;
                let pool = PgPoolOptions::new()
                    .max_connections(8)
                    .acquire_timeout(Duration::from_secs(2))
                    .connect(db.url.expose_secret())
                    .await
                    .map_err(|error| format!("cannot connect to PostgreSQL: {error}"))?;
                sqlx::migrate!()
                    .run(&pool)
                    .await
                    .map_err(|error| format!("migration failed: {error}"))?;
                let listener = TcpListener::bind("127.0.0.1:8080").await?;
                Ok((listener, pool))
            },
            |cx, (listener, pool)| async move {
                let routes = Router::new().route("/orders", get(orders)).with_state(pool.clone());
                Http::new(routes)
                    .local_only()
                    .serve_with_listener(listener, cx.lifecycle().clone())
                    .await?;
                pool.close().await;
                Ok(())
            },
        )
        .await
}
```

Run `cargo run`. After `HTTP listening`, try `curl http://127.0.0.1:8080/orders`
in another terminal. Expect `0`. If the connection or migration fails,
preparation stops before the server listens. The error says why, without
the URL or password. A stopped database appears as a pool timeout because
SQLx retries refused connections.

A failed query returns [an error response](errors.md) without database
details and writes a log entry. A missing table gives 500. A lost
connection usually gives 503.

This pool allows eight connections per server. The two-second limit covers
getting a connection. Use PostgreSQL's `statement_timeout` to limit query time.

## Deploy several servers

Move the `sqlx::migrate!()` call into one deployment job. Run it before
starting the new servers and stop the rollout if it fails. Servers then
avoid waiting for the migration lock and can run without permission to
change tables. Grant the server's role access to new tables in the same
migration. Keep changes compatible with servers still running. With this
split you can also return to an older server, which would refuse to start
if it ran the migrations itself and found a newer one in the database.
Skip the older version's migration job when you do.

For a database on another host, add the SQLx feature `tls-rustls-ring` and
set `sslmode=verify-full` in the URL. Without a TLS feature, the default
`sslmode=prefer` allows a plain text connection without warning, while
`verify-full` fails to connect. If a private CA signed the certificate,
also add `sslrootcert=/path/to/ca.crt`. To accept requests and probes from
other hosts, bind a reachable address and remove `local_only()`.

For a [PostgreSQL journal](jobs.md#share-a-postgresql-journal), run
`PgStore::migrate(&pool).await?` in the same step before `PgStore::open`.
Grant the server role `USAGE` on the `kelson_message` schema and `SELECT`,
`INSERT`, `UPDATE` and `DELETE` on all seven journal tables. PostgreSQL grants
`EXECUTE` to `PUBLIC` by default on the six functions in the
[privilege check](../../../crates/message/src/postgres/privileges.sql).
If your database administrator revoked that access, ask them to grant
`EXECUTE` on those functions to the server role.
The worker pool copies the application pool's connection options and runs
without its connection hooks.

To save an order and its job together, call `send_in` just before committing
the insert, as in [`place`](../../../crates/message/README.md#postgresql).

## Handle an outage

Use Kelson's `/health/ready` for readiness. There is no built-in `/readyz`.
Follow [Spring Boot's default](https://docs.spring.io/spring-boot/reference/actuator/endpoints.html#actuator.endpoints.kubernetes-probes)
and leave a shared database out of the probe. A brief outage could otherwise
take every server out of rotation. Here readiness stays at 200 while
`/orders` usually returns 503. SQLx can reconnect on the next request after recovery.

For a fault specific to one server, `Http::ready_when` can read a flag set
by a background task. The check must return immediately and only changes
the probe response. Run any queries in the task.

## Shut down

Press Ctrl+C once. On [graceful shutdown](app.md#run-background-tasks),
`serve_with_listener` returns after open requests finish. The service then
closes the pool.

If a `cx.spawn` task uses the pool, that is too early. Keep a clone of the
pool outside `run_prepared`. Close it after a clean return, when all
supervised tasks have finished. Handle `RunError::Forced` immediately.
After `RunError::Unreaped`, some tasks may still be running.
