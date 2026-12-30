# Send live updates to a browser with SSE

[All guides](../README.md)

Use server-sent events (SSE) to tell a page when to read fresh data. Here,
clicking **Add one** in one tab updates a counter in every tab.
Use a [job journal](../service/jobs.md) for work you cannot afford to lose.

## Run one server

Run `cargo new --bin updates`. Add these lines under `[dependencies]` in
`updates/Cargo.toml`.

```toml
futures-util = "0.3"
kelson = { version = "0.1", features = ["http"] }
tokio = { version = "1", features = ["macros", "rt", "sync", "time"] }
```

Replace `updates/src/main.rs`. The handler gets the server's
[shutdown signal](../service/lifecycle.md#shut-down-a-service) from
`RequestContext`.

```rust
use std::convert::Infallible;

use futures_util::{StreamExt, stream};
use kelson::{
    App, RunError,
    http::{RequestContext, axum::{
        Router, extract::State, routing::get,
        response::{Html, IntoResponse, sse::{Event, KeepAlive, Sse}},
    }},
};
use tokio::sync::watch;

async fn events(
    ctx: RequestContext,
    State(changes): State<watch::Sender<()>>,
) -> impl IntoResponse {
    let updates = stream::unfold(changes.subscribe(), |mut rx| async move {
        rx.changed().await.ok()?;
        let event = Event::default().data("refresh");

        Some((Ok::<_, Infallible>(event), rx))
    });

    Sse::new(updates.take_until(async move { ctx.lifecycle().closed().await }))
        .keep_alive(KeepAlive::default())
}

use std::sync::atomic::{AtomicUsize, Ordering};

static COUNT: AtomicUsize = AtomicUsize::new(0);

async fn count() -> String {
    COUNT.load(Ordering::Relaxed).to_string()
}

async fn increment(State(changes): State<watch::Sender<()>>) {
    COUNT.fetch_add(1, Ordering::Relaxed);
    changes.send_replace(());
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    let routes = Router::new()
        .route("/", get(|| async { Html(include_str!("../index.html")) }))
        .route("/count", get(count).post(increment))
        .route("/events", get(events))
        .with_state(watch::Sender::new(()));

    App::new("updates").http(routes).run().await
}
```

Create `updates/index.html`. Read the count when the stream opens and on
each message. Run one read at a time. Changes during a read trigger one more.

```html
<button>Add one</button> <output></output>
<script>
  let reading = false, changed = false;
  async function refresh() {
    changed = true;
    if (reading) return;
    reading = true;
    while (changed) {
      changed = false;
      const value = await fetch("/count", { cache: "no-store" })
        .then((response) => response.ok ? response.text() : null).catch(() => null);
      if (value !== null) document.querySelector("output").value = value;
    }

    reading = false;
  }

  function connect() {
    const events = new EventSource("/events");
    events.onopen = events.onmessage = refresh;
    events.onerror = () => {
      if (events.readyState === EventSource.CLOSED) setTimeout(connect, 3000);
    };
  }

  connect();
  setInterval(refresh, 60_000);
  document.querySelector("button").onclick = () => fetch("/count", { method: "POST" });
</script>
```

Run `KELSON__LISTEN__HTTP=127.0.0.1:8080 cargo run` in `updates` and open
<http://127.0.0.1:8080/> in two tabs.
Click **Add one**. Both tabs should show 1. A slow tab needs only the
latest count, so `watch` can combine several changes into one notification.

For private data, check access on both routes. Use `broadcast` only if
you need to filter individual changes for each tab.

## Shut down with a tab open

Press Ctrl+C once. The server waits for open responses to finish. Without
`take_until`, one idle tab can make the app miss its 30-second deadline.
`ctx.lifecycle().closed()` ends the stream when the server stops accepting requests.
A client that stops reading can still block a write and delay shutdown.

Restart the server. [`EventSource`](https://html.spec.whatwg.org/multipage/server-sent-events.html)
reconnects when the stream ends. The page reads 0 because the count was
in memory. A proxy's 502 stops automatic retries, so the page opens a new
stream after three seconds. `EventSource` hides the status. For private
streams, check the session before retrying. If `fetch` returns 401, wait for sign-in.

## What the HTTP limits cover

The [request timeout](service.md#request-and-response-limits) and the
`http.request` span cover response creation. The stream can keep sending
events past the deadline. Tower's `GlobalConcurrencyLimitLayer`
releases its slot when the response is ready. By default, successful requests
have no access log. Gzip skips SSE. After 15 idle seconds, `KeepAlive`
sends a comment without firing `onmessage`.

Browsers often allow six HTTP/1.1 connections per host. Six open streams
can block even **Add one**. For many tabs, serve HTTP/2 through a proxy.

## Share changes across servers

Each server uses one PostgreSQL connection for a `PgListener` that forwards
changes to its tabs. Run this once in a local test database.

```sql
CREATE TABLE counters (id integer PRIMARY KEY, value bigint NOT NULL);
INSERT INTO counters VALUES (1, 0);
```

Add these dependencies to `Cargo.toml`.

```toml
kelson-error = { version = "0.1", features = ["sqlx"] }
sqlx = { version = "0.9", default-features = false, features = ["runtime-tokio", "postgres"] }
tracing = "0.1"
```

Replace `use std::sync::atomic` through `increment`. Calling `pg_notify` in
the update sends the row ID only on commit. By default, a
[`NOTIFY` payload](https://www.postgresql.org/docs/18/sql-notify.html) must be under 8,000 bytes.

```rust
use std::time::Duration;
use kelson::{http::{Http, axum::Extension}, lifecycle::Handle};
use sqlx::{PgPool, postgres::{PgListener, PgPoolOptions}};

async fn count(Extension(pool): Extension<PgPool>) -> kelson_error::Result<String> {
    let value: i64 = sqlx::query_scalar("SELECT value FROM counters WHERE id = 1")
        .fetch_one(&pool).await?;

    Ok(value.to_string())
}

async fn increment(Extension(pool): Extension<PgPool>) -> kelson_error::Result<()> {
    sqlx::query("UPDATE counters SET value = value + 1 WHERE id = 1
                 RETURNING pg_notify('counts', id::text)")
        .execute(&pool).await?;

    Ok(())
}

async fn listen(pool: &PgPool, changes: &watch::Sender<()>) -> sqlx::Result<()> {
    let mut db = PgListener::connect_with(pool).await?;
    db.listen("counts").await?;
    loop {
        changes.send_replace(());
        let _ = db.try_recv().await?;
    }
}

async fn relay(pool: PgPool, changes: watch::Sender<()>, stop: Handle) -> sqlx::Result<()> {
    let retry = async {
        while let Err(error) = listen(&pool, &changes).await {
            tracing::warn!(%error, "retrying LISTEN");
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };

    tokio::select! {
        () = stop.closed() => Ok(()),
        () = retry => Ok(()),
    }
}
```

PostgreSQL drops notifications while a listener is offline. The loop refreshes
tabs after [`LISTEN`](https://www.postgresql.org/docs/18/sql-listen.html)
and each notification. It also refreshes when SQLx resubscribes and
`try_recv` returns `None`. A listener can fail silently, so the page
also reads once a minute.

Replace `main` to run the PostgreSQL listener as a supervised background
task. Use `run_with` here so `cx.spawn` can start the listener. The SSE
handler still gets its shutdown signal from `RequestContext`. See
[Use PostgreSQL with SQLx](../service/database.md) for pool limits and errors.

```rust
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    App::new("updates").run_with(|cx| async move {
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .acquire_timeout(Duration::from_secs(2))
            .connect(&std::env::var("DATABASE_URL")?).await?;
        let changes = watch::Sender::new(());
        let stop = cx.lifecycle().clone();
        cx.spawn("counts", relay(pool.clone(), changes.clone(), stop.clone()));

        let routes = Router::new()
            .route("/", get(|| async { Html(include_str!("../index.html")) }))
            .route("/count", get(count).post(increment))
            .route("/events", get(events))
            .layer(Extension(pool))
            .with_state(changes);
        let addr = std::env::var("LISTEN_ADDR")?.parse()?;
        Http::new(routes).serve(addr, stop).await?;

        Ok(())
    }).await
}
```

Set `DATABASE_URL` to the same test database in two terminals. Run
`LISTEN_ADDR=127.0.0.1:8080 cargo run` in one and
`LISTEN_ADDR=127.0.0.1:8081 cargo run` in the other. Open both addresses in
a browser. Click **Add one** on port 8080 and watch the count on port 8081.
