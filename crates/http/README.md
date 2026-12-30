# kelson-http

Serve axum routes with health probes, request limits, safe error bodies and
graceful shutdown. Your handlers stay ordinary axum handlers. By default,
`Http` adds request IDs, compresses responses with gzip and returns 503 once
shutdown closes admission. With `languages` or `texts`, handlers can read the
request language. Errors use that language when a translation is available.

Add these dependencies to `Cargo.toml`. You need Rust 1.101 or later.

```toml
[dependencies]
kelson-http = "0.1"
tokio = { version = "1", features = ["macros", "rt", "signal", "time"] }
```

```rust,no_run
use std::{pin::pin, time::Duration};

use kelson_http::{
    Http,
    axum::{Router, routing::get},
    lifecycle::Lifecycle,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();

    let routes = Router::new().route("/", get(|| async { "hello" }));
    let address = ([127, 0, 0, 1], 3000).into();
    let mut server = pin!(Http::new(routes).serve(address, lifecycle.handle()));
    tokio::select! {
        result = &mut server => return result,
        signal = tokio::signal::ctrl_c() => signal?,
    }

    let drain = lifecycle.quiesce();
    let finish = async { tokio::join!(server, drain.wait()) };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(5), finish).await?;

    result
}
```

Press Ctrl+C to stop. `quiesce` closes admission, and the example waits up
to five seconds for requests to finish and connections to close. If they take
longer, it exits with a `TimedOut` error.

## Limits

- `serve` binds a TCP listener. Pass an already bound listener to `serve_with_listener`.
  Both speak HTTP/1 without TLS and supply the peer's `ConnectInfo<SocketAddr>`.
  Both accept cleartext HTTP/2 if any dependency enables `hyper-util/http2`,
  including through `axum/http2`. WebSocket upgrades require HTTP/1.1.
- Both methods close an HTTP/1 connection if the client takes more than
  30 seconds to send the headers of a request. This includes idle time before
  the first request and between requests. Change the limit with
  `header_read_timeout(Duration::from_secs(10))` or disable it with
  `header_read_timeout(None)`. Serving the router from `into_router` with
  `axum::serve` leaves headers without a time limit.
- If a client stops partway through HTTP/1 headers, shutdown waits at most
  the remaining header time when the limit is on. HTTP/2 connections have
  no such timeout. An idle HTTP/2 connection or a streaming response can
  delay shutdown indefinitely, so bound the total wait as above.
- By default there is no connection limit. `max_connections` takes a
  `NonZeroUsize` and counts connections per listener, including clients
  that have sent no headers. The listener waits for a free slot unless you
  call `close_when_full()` to close new connections without a response.
  A WebSocket upgrade frees the HTTP slot. To limit WebSockets separately,
  hold a permit from a shared `Handle::limited` limit for each open socket.
- The gzip layer can change the status to 406 after a handler has finished
  if the client rejects both gzip and uncompressed responses.
  `without_compression()` omits the layer even if another dependency enables
  the `compression` feature.
- The request body is not read before your code runs. Extractors stop at
  axum's `DefaultBodyLimit`, 2 MiB by default. A handler that reads the raw
  body must limit it itself.
- If a handler leaves an HTTP/1 body unread, up to 2 MiB of it is read and
  dropped, for at most 5 seconds, before the response is sent. If the body
  does not end within those bounds, the response closes the connection.
- A request has 30 seconds from admission to produce a response.
  `RequestTimeout` changes that for the routes under it.
  In a handler, extract `RequestContext` to read the time left with
  `remaining()` or end a stream on `lifecycle().closed()`.
- `/health/live`, `/health/ready` and `/health/startup` are reserved for probes.
  Use `without_health()` to leave those paths to your routes and fallback.
- `local_only()` admits only loopback callers whose Host, and Origin if sent,
  name the listener, and refuses what a browser marks as sent by another origin,
  except a link that opens a page. `proxied_origins` also admits the addresses
  that a reverse proxy on this computer serves. Neither authenticates anyone.
  Both refuse a request whose target has an authority, as most HTTP/2 requests
  do.

## Features

`kelson-http` enables `compression` and `opentelemetry` by default. Set
`default-features = false` on this dependency to omit both and list any you
want to keep in `features`.

| Feature | Adds |
| --- | --- |
| `compression` | gzip response compression from tower-http |
| `opentelemetry` | W3C trace context and baggage from request headers |
| `i18n` | `Http::texts`, which translates errors with the files of `texts!` |
| `websocket` | `websocket::Upgrade` for WebSockets on HTTP/1.1 GET routes |

With `opentelemetry`, a caller can set the request's trace ID by sending a
valid `traceparent` header. The ID can also appear in error responses. To
ignore trace context from untrusted callers, strip `traceparent`, `tracestate`
and `baggage` in middleware added with `Http::layer`. It runs before `Http`
reads those headers.

Without `opentelemetry`, `Http` ignores `traceparent`, `tracestate` and
`baggage` and attaches no OpenTelemetry context. It still creates the
`http.request` tracing span and uses a random 32-digit hexadecimal ID for
both its `trace_id` and the error renderer's optional `ResponseField::TraceId`.
The same ID supplies `x-request-id` when the client sends no usable request ID.
If you export traces, keep the feature on and use `opentelemetry` 0.33 in
your exporter. Other release lines do not share the same trace context.

The WebSocket callback receives a `websocket::WebSocket<websocket::Upgraded>` and a
lifecycle handle. The [JSON-RPC server](https://github.com/Yon-Fandorin/kelson/blob/main/crates/http/examples/rpc_ping.rs)
uses `keep_alive_timeout` to drop silent clients. Its receive loop tries to
send close code 1001 when it sees admission close. A blocked send can delay
that check past the shutdown deadline. The example's `main` does not handle
signals, so Ctrl+C ends it immediately.

Exchange text with `recv_text` and `send_text`. For your own JSON types, add
`kelson-websocket` with its `json` feature and call `recv_json` and `send_json`
on the socket. For JSON-RPC, add `kelson-jsonrpc` with its `websocket` feature
and pass the socket to `Connection::from_websocket`.
Keep the callback running while the connection is in use so shutdown can wait
for it. For binary messages or direct access to control frames, enable axum's
`ws` feature.

## Documentation

- [API documentation](https://docs.rs/kelson-http)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
