# Serve an HTTP API

[All guides](../README.md)

## Start a loopback service

Run `cargo new --bin prices`. Add these lines under `[dependencies]` in
`prices/Cargo.toml`.

```toml
kelson = { version = "0.1", features = ["http", "i18n"] }
kelson-error = "0.1"
tokio = { version = "1", features = ["macros", "rt"] }
```

Create `prices/kelson.toml`. The listener requires an explicit IP address
and port. This example accepts connections from the local machine.
It has no authentication or TLS.

```toml
[listen]
http = "127.0.0.1:8080"
```

The service answers in English or Korean. Put the texts of each language in
`prices/locales`. This is `prices/locales/en/app.ftl`.

```ftl
doubled = Twice the price is { $price }.
```

This is `prices/locales/ko/app.ftl`.

```ftl
doubled = 두 배 가격은 { $price }입니다.
```

Replace `prices/src/main.rs` with the following code.

```rust
use std::borrow::Cow;

use kelson::{
    App, RunError,
    http::{Http, axum::{Router, extract::Path, routing::get}},
    i18n::{Language, t},
};
use kelson_error::{Renderer, ResponseField};

mod text {
    // The first language is the default.
    kelson::i18n::texts!("locales", ["en", "ko"]);
}

async fn price(language: Language, Path(value): Path<u32>) -> Cow<'static, str> {
    let price = u64::from(value) * 2;

    t!(language, text::Text::Doubled, price)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    let routes = Router::new().route("/double/{value}", get(price));

    let renderer = Renderer::new().include([ResponseField::TraceId]);
    let http = Http::new(routes).texts(text::all()).renderer(renderer);

    App::new("prices").http(http).run().await
}
```

Run `cargo run` in `prices`. After `HTTP listening` appears, use a second
terminal to try these requests.

```sh
curl -i http://127.0.0.1:8080/health/ready
curl -i -H 'x-request-id: demo-1' http://127.0.0.1:8080/double/21
curl -i -H 'Accept-Language: ko' http://127.0.0.1:8080/double/text
```

Expect 200 for readiness, then 200 with `Twice the price is 42.` and
`x-request-id: demo-1`. The third request returns 400 with
`application/problem+json`, code `kelson.invalid_request`, a Korean detail and
a trace ID. Press Ctrl+C once in the first terminal to
[shut down](../service/app.md). If the port is busy, change it in the file and
in the URLs.

## Answer in the language of the request

`Http::texts` gives each request one of the languages of your `texts!` module,
the one that its `Accept-Language` header asks for, or else the first. A handler
takes it as a `Language` argument. Without translation files, pass a list to
`Http::languages` instead. With neither, a handler that takes a `Language`
answers with 500.

Reading the language adds `Vary: Accept-Language` to the response. For a
rendered error, `Content-Language` names the language of the detail when
known. If the renderer cannot identify that language, it omits the header.
For other responses, `Http` sets `Content-Language` to the last language
read unless you set the header or the status is 304.

Translate your errors in `errors.ftl` beside the texts, keyed by the error
code, as `order-not_found` for `order.not_found`. Where one is missing, the
default language or the message of `#[error]` shows; a test can require a
message for every public code. See
[Translate an error](../../../crates/error/README.md#translate-an-error).
Cargo does not notice a new translation file by itself, so add this `build.rs`
beside `Cargo.toml`:

```rust
fn main() {
    println!("cargo::rerun-if-changed=locales");
}
```

To style the values of a text apart from its words, take the text in parts with
`Language::parts` or `t_parts!`. Each translation puts the values in its own
order, so find one by its `name` and not by its place. Add this function to
`prices/src/main.rs` to render the `doubled` message as Markdown with the price
in bold.

```rust
use kelson::i18n::{Part, t_parts};

fn with_bold_price(language: Language, price: u64) -> String {
    t_parts!(language, text::Text::Doubled, price)
        .into_iter()
        .map(|part| match part {
            Part::Literal(text) => text.into_owned(),
            Part::Value { name: "price", text, .. } => format!("**{text}**"),
            Part::Value { text, .. } => text,
        })
        .collect()
}
```

Remove the `Cow` and `t` imports and replace the `price` handler.
After a restart, `/double/21` returns `Twice the price is **42**.` in English.

```rust
async fn price(language: Language, Path(value): Path<u32>) -> String {
    let price = u64::from(value) * 2;

    with_bold_price(language, price)
}
```

To use a language that a user saved, take `RequestLanguage` in a middleware
and set it before the handlers run. Errors follow it too. This one reads a
`lang` cookie:

```rust
use kelson::{
    http::axum::{
        extract::Request,
        http::{HeaderValue, header},
        middleware::Next,
        response::Response,
    },
    i18n::RequestLanguage,
};

async fn saved_language(language: RequestLanguage, request: Request, next: Next) -> Response {
    let cookies = request.headers().get(header::COOKIE);
    let saved = cookies.and_then(|value| value.to_str().ok()).and_then(|cookies| {
        cookies
            .split("; ")
            .find_map(|cookie| cookie.strip_prefix("lang="))
    });
    if let Some(tag) = saved {
        language.set(tag);
    }

    let mut response = next.run(request).await;
    // The answer depends on the cookie too, which a cache has to know.
    let vary = HeaderValue::from_static("Cookie");
    response.headers_mut().append(header::VARY, vary);

    response
}
```

Add it to your routes with
`.layer(kelson::http::axum::middleware::from_fn(saved_language))` before you
pass them to `Http::new`. An unsupported tag in the cookie changes nothing.
Call `set` before anything reads the language.

Outside the router of `Http`, extracting the request language returns 500.
An outer layer can use `text::languages().for_headers(request.headers())` to
choose a language directly from `Accept-Language`. Add `Vary: Accept-Language`
to a response in that language, because `Http` does not see it.

Read the language before you return the response. A first read after that, as
in a streaming body, adds neither header. So take the `Language` in the handler
and move it into the stream, and give a spawned task the `Language` too.

To unit test a handler that takes a `Language`, call it with one such as
`text::languages().for_tag("ko")`. A `RequestLanguage` has no public
constructor, so test a middleware that takes it by sending a request to
`Http::new(routes).texts(text::all()).into_router(handle)` with tower's
`oneshot`. Import `use kelson::http::tower::ServiceExt;` in the test.
Call `mark_ready` on the `Lifecycle` that provides the handle and keep it
until the response arrives.

## Choose how to run handlers

For the default HTTP settings, pass an axum router to `App::http(routes)`.
Register other configuration sections first. The HTTP service owns
`listen` and runs as the application's single service task.

To announce a port before serving, bind port zero and pass the same listener
to `Http::serve_with_listener`. With `kelson-http`, the caller marks the lifecycle
ready and decides when to shut down. With `App`, [bind during
preparation](../service/app.md#bind-a-listener-before-readiness).

```rust
use kelson_http::{Http, axum::Router, lifecycle::Handle, tokio::net::TcpListener};

async fn serve(routes: Router, lifecycle: Handle) -> std::io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    println!("Listening on {}", listener.local_addr()?);

    Http::new(routes).serve_with_listener(listener, lifecycle).await
}
```

Both `Http::serve` and `Http::serve_with_listener` supply the peer's
`ConnectInfo<SocketAddr>` and try to set `TCP_NODELAY` on each connection.
If you pass the router from `Http::into_router` to `axum::serve` yourself, set
`TCP_NODELAY` with axum's `ListenerExt::tap_io`. Otherwise a small write,
such as a WebSocket message, can wait tens of milliseconds.
That setup skips `Http::header_read_timeout`, `Http::max_connections` and
`Http::close_when_full`. With `axum::serve`, set a header timeout at a reverse
proxy if you need one.

## Limit concurrent connections

By default each listener accepts any number of connections. To limit a
listener to 256, pass the configured `Http` to `App::http` or call
`Http::serve` or `Http::serve_with_listener` on it.

```rust
use std::num::NonZeroUsize;

let http = Http::new(routes).max_connections(NonZeroUsize::new(256).unwrap());
```

When all slots are in use, the listener waits for a free slot before
accepting another connection. Waiting helps avoid losing requests during
short bursts. A connection in the operating system's queue can already
look connected to the client.

Chain `.close_when_full()` after `.max_connections(...)` to accept and
immediately close new connections without a response when all slots are in
use. A client or load balancer can then try another server right away.
Without a limit, `close_when_full()` has no effect.

Unlike a request limit set with `Handle::limited`, the connection limit
counts clients that have yet to send any headers. If you turn off
`header_read_timeout`, a silent client can hold a slot indefinitely.
Even with that timeout, a client that does not read its response or an
idle HTTP/2 connection can hold one. Health probes on this listener need
a slot too.

A WebSocket upgrade frees the HTTP slot. To limit open WebSockets,
create one limit with `Handle::limited` and share it across handlers.
Call `try_admit` before `on_upgrade` and reject the upgrade if it fails.
Move the permit into the callback and hold it until the socket closes.

## Queue a job from a handler

Start with the [report service](../service/app.md#serve-http-and-process-jobs).
It uses `kelson` with `http`, `kelson-message`, `serde` with `derive` and
`tokio` with the features listed there. To let the caller choose the month
and get the command ID, replace `submit` with this handler.

```rust
use kelson::http::axum::extract::Path;

async fn submit(
    State(app): State<Dispatcher>,
    Path(month): Path<u8>,
) -> kelson_message::Result<(StatusCode, String)> {
    let id = app.send(BuildReport { month }).await?;

    Ok((StatusCode::ACCEPTED, id.to_string()))
}
```

In `App::run_with`, start the worker once with
`cx.spawn("jobs", async move { worker.run().await });` as before.
Replace `let routes` to pass the month in the URL and share the dispatcher.

```rust
let routes = Router::new()
    .route("/reports/{month}", post(submit))
    .with_state(jobs);
```

Start the service and run `curl -i -X POST http://127.0.0.1:8080/reports/7`.
The handler returns `202 Accepted` and the ID without waiting for the worker
to print `Building report for month 7`.

To queue several commands together, create a context with `let mut cx = app.cx();`,
stage each command with `cx.send(command)?;` and call `cx.commit().await?;` once.
If you also need a database pool, put it and the dispatcher in a struct
that derives `Clone`, pass it to `with_state` and take `State<YourStruct>` in
the handlers.

## Choose where to add middleware

Add middleware to the routes you pass to `Http::new` to use the service's
local access checks, request timeout, error bodies, language and logging.
Use `Http::layer` to run before `local_only`, health probes and admission.
The last layer added runs first. A layer that answers directly skips those
checks and services, including gzip and the wait for an unread request body.
It has no timeout and `Http` does not catch its panics. As with axum's
`Router::layer`, it runs after routing, so it cannot rewrite the path.

By default CORS is off. Add `tower-http` 0.7 with the `cors` feature to use
`tower_http::cors::CorsLayer`. With `Http::new(routes).layer(cors)`, the layer
answers OPTIONS even after admission closes. By default it adds `Vary` only for
request headers that affect its CORS response. `CorsLayer::permissive()` adds
none. You can pass that `Http` to `App::http` or call `serve`,
`serve_with_listener` or `into_router` on it.

## Limit the request rate

Use Tower middleware for rate limits. In the [prices service](#start-a-loopback-service),
add `tower_governor = "0.8"` to the dependencies and put this after `let routes`.

```rust
use tower_governor::{
    GovernorLayer, governor::GovernorConfigBuilder, key_extractor::GlobalKeyExtractor,
};

let limit = GovernorConfigBuilder::default()
    .key_extractor(GlobalKeyExtractor)
    .per_second(10)
    .burst_size(2)
    .finish()
    .expect("the period and burst size are positive");
let routes = routes.layer(GovernorLayer::new(limit));
```

All clients on this server share a burst of two requests. The limit allows
one more request every ten seconds. Call `GET /double/21` three times in
quick succession to see 200, 200 and 429. Health probes stay outside the limit.

## Omit gzip or trace propagation

When you depend on `kelson-http` directly, set `default-features = false` to
omit both. To keep one, list it in `features`, for example
`features = ["compression"]`. The `http` feature of `kelson` enables both.

- Without `compression`, `Http` skips gzip and leaves `Vary` and `Content-Length`
  alone during encoding negotiation. Use `Http::without_compression` to ensure
  that another dependency enabling this feature cannot turn gzip on for your service.
- Without `opentelemetry`, `Http` leaves `traceparent`, `tracestate` and
  `baggage` for your code to read. It does not attach a parent or baggage to
  the request. The `http.request` span and error logs remain. The span's
  `trace_id` and the optional `ResponseField::TraceId` in error bodies use a
  random 32-digit hexadecimal ID generated for each request. With the feature
  on, `Http` uses that ID only when there is no valid OpenTelemetry span.
  A missing or invalid `x-request-id` gets the generated ID. A client-supplied
  `x-request-id` never sets the trace ID. Keep the feature on if you export
  traces, or these IDs will not match the exported ones.

## Request and response limits

- Register every route before wrapping the router. By default the service
  reserves the three probe paths below. They accept GET and HEAD independently
  of admission. `Http::without_health` sends all methods on those paths through
  normal admission to your routes and fallback and skips any `ready_when` check.
  If you answer a readiness probe yourself, return 200 only while
  `Handle::phase()` is `Phase::Ready`.
- With `App::http`, `Http::serve` or `Http::serve_with_listener`, an HTTP/1
  client has 30 seconds to send each set of request headers. The clock starts
  when the server waits for the first request or the next one on a keep-alive
  connection. When time runs out, the server closes the connection without a
  response. Use `Http::new(routes).header_read_timeout(Duration::from_secs(10))`
  to change the limit or pass `None` to turn it off. It ends when the headers
  arrive. If any dependency enables `hyper-util/http2`, including through
  `axum/http2` or `kelson-http-client/http2`, the server also accepts
  cleartext HTTP/2. HTTP/2 connections have no header timeout.
- The service does not read the request body before your code runs.
  Authentication and other layers can reject a request first. A handler that
  takes no body can finish before the body arrives, even if it never does.
- Extractors stop at axum's `DefaultBodyLimit`, 2 MiB by default. A handler
  that reads from `Request` or `Body` must limit the body itself. Request
  trailers reach it. A handler that does not read the body, such as one that
  takes `Option<Json<T>>` and gets no `Content-Type`, accepts any length.
- The service joins body chunks below 4 KiB. After the first thousand or so,
  each may be held back for a millisecond or two (about 15 ms on Windows,
  whose timers are coarser) to join what follows. A handler that replies to
  one small message at a time then gets through only a few hundred a second,
  or fewer than a hundred on Windows.
- An extractor reads up to its limit before it returns 413. To reject a
  request by its `Content-Length` instead, enable the `limit` feature of
  tower-http 0.7 and add `RequestBodyLimitLayer`.
- Before it sends the response to an admitted HTTP/1 request, the service
  reads and drops what your code left of the body, up to 2 MiB and for at
  most 5 seconds. Error responses get the same treatment, including the 500
  of a panic, the 504 of a timeout and the 503 of the shutdown deadline.
  After the timeout or the shutdown deadline it reads only what has arrived.
  Neither deadline replaces a response that your code has already returned.
- The response closes the connection if the end of the request body is not
  reached, if the body has failed, or if the client still waits for
  `100 Continue`.
- `MultipartError` turns a body that breaks off into a 500 and an error log.
  Map that 500 to a Kelson `InvalidArgument` error if clients can cause it.
- The separate 30-second request timeout starts at admission, after any
  `Http::layer` middleware. It includes reading the body and awaiting the
  handler. A request that your code has not answered by then gets 504.
  [`RequestTimeout`](#accept-large-uploads) changes it for the routes under
  it, and the innermost layer wins. Put it outside an authentication layer
  that may take longer than 30 seconds.
- Cancellation is cooperative. The router checks for cancellation before
  entering the handler and each time it resumes the request. It cannot
  interrupt synchronous work inside a handler. A request that your code has
  not answered by the shutdown deadline gets 503, however long its timeout is.
  While part of the body is unread, the service may not notice that the client
  has disconnected, so your code can run on until it finishes or times out.
- The timeout and the admission permit cover the request through response
  creation. A body that you move into the response or a spawned task is
  outside both. Response streaming and upgraded connections need their own
  limits.
- The service echoes a single `x-request-id` of 1 to 128 ASCII letters,
  digits, dots, underscores or hyphens. Otherwise it generates one. Treat
  IDs and incoming W3C trace context and baggage as untrusted metadata.
- Exported traces name the request span `{method} {route}`, such as
  `GET /orders/{id}`, or give the method alone when axum reports no route, as
  for route misses, health probes and services added with `nest_service`. The
  name holds the route template, never the requested path. A method outside
  the HTTP conventions appears as `HTTP`, with `_OTHER` in
  `http.request.method` and the method itself in
  `http.request.method_original`. A 5xx response marks the span as an error
  and records its status code in `error.type`. Logs on standard error keep the
  span name `http.request` and show the exported name in the `otel.name` field.
- The default gzip layer accepts `Accept-Encoding: *`. A client that sends
  `gzip;q=0` alone gets an uncompressed response. If it rules out both gzip
  and uncompressed responses, for example with `*;q=0` or `identity;q=0`
  alone, the layer changes the status to 406 and keeps the body. This also
  applies to error responses and health probes, so a 500 reaches that client
  as a 406. The handler has already run and the request span records the
  earlier status. Check whether a write took effect before retrying it.
- The service skips gzip when a response has an `ETag`, `Content-Digest`,
  `Repr-Digest`, `Digest` or `Content-MD5` header. This preserves the bytes
  the handler validated. When the service replaces an error body,
  it removes these headers before deciding whether to compress the new body.
  `Http::without_compression` omits the gzip layer entirely.
- The HTTP layer applies the language and trace context of a request when a
  handler returns a Kelson error. `Content-Language` identifies the language
  of the detail when known, including any fallback. To add optional members
  such as the trace ID, or to change the body, give a
  [renderer](../service/errors.md) to `Http::renderer`. Its translations come
  before those of `Http::texts`. `init_http_renderer` sets one for the whole
  process, which serves only where `Http::renderer` is not set.
- A spawned task does not inherit the renderer context. Return its error
  to the handler for conversion or use `RenderContext::scope_http` in the
  task. A context that you make there has neither the renderer of
  `Http::renderer` nor the translations of `Http::texts`, which only the
  errors that the handler returns get. Subject to the header limit below, the
  router leaves previously rendered Kelson error bodies intact.
- To keep input and internal diagnostics out of responses, the service
  replaces some error bodies with Problem Details. It leaves a rendered Kelson
  error as it is. It replaces the body of any other response that has
  - status 400, 404, 405, 413, 415 or 422 and either no `Content-Type` or
    `text/plain`, which covers axum's rejections and route misses, or
  - status 500, whatever the body.
- Your own plain-text errors are replaced too. The client gets
  `kelson.not_found` instead of the text of
  `(StatusCode::NOT_FOUND, "coupon expired")`. Return a Kelson error to keep a
  domain code, subject to the header limit below.
- A 400, 404, 405, 413, 415 or 422 response of another media type, such as
  JSON or HTML, keeps its body and headers. The service adds no
  `Cache-Control` to it, so set your own if a cache must not store it. A
  repeated `Content-Type`, or one that does not start with a valid media type,
  counts as missing. Kelson does not report a kept response, so it adds no error log and does not count in
  `kelson.errors`.
- Leave request input out of the bodies that are kept. For example, `validator`'s
  `ValidationErrors` returned as JSON sends each rejected value in
  `params.value`. A Kelson error made from them leaves it out.
- Handler panics caught during unwinding return 500. If the error renderer
  itself fails while converting a plain response, the service returns a
  default 500 Problem Details body. Streaming failures after headers leave
  the handler fall outside this protection.
- The service counts distinct header names in the response returned by the
  route. The limit is 6,545 for a response whose body the service replaces,
  6,547 for an already rendered Kelson error or a response whose request
  language was read, and 6,549 for any other. Above the applicable limit, the
  service replaces the response with the default renderer's 500 Problem
  Details.

| Probe | Returns 200 when |
| --- | --- |
| `/health/live` | The router can respond. |
| `/health/startup` | Startup has ended. |
| `/health/ready` | The lifecycle is ready and any configured readiness check passes. |

An unhealthy probe returns 503. Readiness turns off at the start of
shutdown. The service still accepts requests during the shutdown delay.
Once admission closes, new requests reaching the admission check get
503 with `Retry-After: 1`. The listener stops accepting connections.
If an HTTP/1 client stops partway through the headers, the server waits at
most the time left on the header timeout.

With `App::http`, `lifecycle.shutdown_timeout` (30 seconds by default) limits
the drain after admission closes. The app then allows up to one second for
cancellation and one more after abort, subject to the total shutdown budget.
Open connections can outlive the serving task. If you call
`Http::serve` or `Http::serve_with_listener` directly, limit the total wait
yourself. An idle HTTP/2 connection can delay shutdown indefinitely, as can
an incomplete HTTP/1 request if you disable the header timeout.

To make readiness depend on application state, add a check with `ready_when`.

```rust
let http = Http::new(routes).ready_when(move || database.is_connected());
```

While the lifecycle is ready, the probe calls the check for each `GET` or `HEAD`
request to `/health/ready` that passes any enabled `local_only` checks. A request
rejected by `local_only` gets 403 without calling the check.

The probe succeeds when the check returns `true`. Have the check read state
and return immediately. It does not run for other paths, methods or lifecycle
phases.

The check affects only the probe. The service keeps admitting other
requests while it returns `false`, and your load balancer decides what
the 503 means.

When two routers share the same HTTP settings, merge the routes first and
combine their readiness checks in one `ready_when`. A later call replaces
the previous check.

```rust
let http = Http::new(prices.merge(orders))
    .ready_when(move || database.is_connected() && cache.is_ready());
```

For separate settings, call `into_router` on each service, then merge the
results. Only the router whose fallback axum keeps answers the probes, unless
a route such as `/{*path}` matches them first. With two default fallbacks,
`a.merge(b)` uses `b`'s. A custom fallback takes precedence, and merging two
custom fallbacks panics.

## Leave time to answer when another service is slow

The `timeout` method in `reqwest` limits how long your handler waits.
It does not send the deadline to the other service. If you use all the
remaining time for that call, Kelson can return 504 before you can answer.

Take `ctx: kelson::http::RequestContext` in a handler that returns
`kelson_error::Result<String>`. Here `client` is a `reqwest::Client` and
`cached` holds the last price as a `String`. Reserve 200 ms to return
that price if the service takes too long.

```rust
use std::time::Duration;

let mut request = client.get(url);
if let Some(remaining) = ctx.remaining() {
    let timeout = remaining.saturating_sub(Duration::from_millis(200));
    if timeout.is_zero() {
        return Ok(cached);
    }

    request = request.timeout(timeout);
}

let fetch = async { request.send().await?.error_for_status()?.text().await };

match fetch.await {
    Ok(price) => Ok(price),
    Err(error) if error.is_timeout() => Ok(cached),
    Err(error) => Err(error.into()),
}
```

`remaining()` follows the innermost `RequestTimeout`. It returns zero after
the deadline and `None` if the deadline is too far away to represent.

## Accept large uploads

To accept a larger body on a route, raise axum's `DefaultBodyLimit` there. A
large upload can also take longer than 30 seconds, so give the route a
`RequestTimeout` too. This app imports files of up to 16 MiB and allows each
request 60 seconds.

```rust
use std::time::Duration;

use kelson::{
    App,
    http::{
        RequestTimeout,
        axum::{Router, body::Bytes, extract::DefaultBodyLimit, routing::post},
    },
};
use kelson_error::Result;

async fn import(file: Bytes) -> String {
    format!("{} bytes", file.len())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let limits = (
        DefaultBodyLimit::max(16 * 1024 * 1024),
        RequestTimeout::new(Duration::from_secs(60)),
    );

    let routes = Router::new().route("/import", post(import).layer(limits));

    App::new("prices").http(routes).run().await?;

    Ok(())
}
```

Small chunks that arrive slowly are barely joined, so a body that trickles in
can take tens of times its length in memory with `Bytes` or `Json`. Where a
route allows both a large body and a long time, read
`request.into_limited_body()` (axum's `RequestExt`), which fails past the
route's limit, and append the chunks to one buffer.

Pass both layers in one tuple, as above. On a method router, a `layer` call
with `RequestTimeout` followed by one with `DefaultBodyLimit` does not
compile, because Rust cannot infer the error type between them.

To change the timeout of every route, add the layer to the router. A layer on
a route still wins.

```rust
let routes = routes.layer(RequestTimeout::new(Duration::from_secs(60)));
```
