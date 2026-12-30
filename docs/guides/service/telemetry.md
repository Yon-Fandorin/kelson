# Logs, traces and metrics

[All guides](../README.md)

## Configure logging

The following example is for standalone use. With `App`, do not call `init`
yourself: `App` initializes telemetry. Use the [App configuration example](app.md#run-a-service).

Create a binary with `cargo new --bin logs`.
Replace the empty dependencies section in `logs/Cargo.toml` and the contents
of `logs/src/main.rs` with the examples below. Run `cargo run` in `logs`.

Call `init` once in your binary before starting workers. If your application
already installs a global tracing subscriber, keep that subscriber and skip
`init`. Libraries can emit events with `tracing` in either case.

```toml
[dependencies]
kelson-telemetry = "0.1"
tracing = "0.1"
```

```rust
use std::time::Duration;

use kelson_telemetry::{Config, Error, Format, init};

fn main() -> Result<(), Error> {
    let config = Config::default().format(Format::Json).level("warn,shop=info");
    let logs = init(config)?;
    tracing::info!(target: "shop", "ready");

    logs.set_level("warn,shop=debug")?;
    tracing::debug!(target: "shop", orders = 3, "batch complete");

    let _ = logs.flush_stderr(Duration::from_secs(1));

    Ok(())
}
```

The default is human-readable output at `info`. Both formats write to standard
error. Each JSON event occupies one line. A separate thread writes the events
so a blocked pipe cannot stall the code that logs. The queue holds up to 1024
events. When it fills, the subscriber drops the standard error copy of each
new event. OTLP export continues independently.

When you record a `dyn std::error::Error` as `error`, the log also lists the
sources of the error. JSON has them in an `error.sources` array, under `fields`
for an event and in the span object for a span. Each entry is the source's own
`Display` text. A database driver can include submitted values there.
`App` records background task failures this way.

To log the summary from `kelson_error::Error`, use `error = %error` before
converting it to a boxed error. [Response error reports](#export-telemetry)
also use Kelson's formatting.

Before exiting, the example calls `flush_stderr` to wait up to one second
for queued events and ignores a `false` result. A `true` result means the
writer tried to write the earlier events in the queue and flush standard
error. It does not guarantee delivery. Returning normally from `main` can
lose the last logs, and dropping a handle does not wait for the writer.

During normal shutdown, `App` shuts down OTLP first if enabled, then calls
`flush_stderr` for you. It waits up to one second of real time for queued
events. On a second shutdown signal, `App` returns immediately without
waiting for the writer. Write the last logs before the service task returns.

Pass a level or a list such as `warn,shop=debug` explicitly. `init` does not
read `RUST_LOG` or install a bridge for the `log` crate. A level change
replaces the whole filter. If any directive is invalid, the previous filter
stays active.

`App` does read `RUST_LOG`, as the environment value of `telemetry.level`.

```sh
RUST_LOG=shop=debug,info ./shop
```

It takes the level from the first of these that is set: `override_value`,
`KELSON__TELEMETRY__LEVEL`, `RUST_LOG`, the profile file, `kelson.toml`, a
`default_value` of yours and the default, `info`. `kelson::config::Config::name`
changes the prefix of `KELSON__TELEMETRY__LEVEL` and the settings file names.
`RUST_LOG` keeps its name. An empty `RUST_LOG` counts as unset. `App` ignores a
value that is not a level or such a list, such as `RUST_LOG=shop` with no level,
and warns on standard error even when the filter is `off`.

### Add a layer

To send logs somewhere else as well, call `init_with` instead of `init` and
give it a list of boxed `tracing-subscriber` layers. With `App`, pass each
layer to `App::log_layer`. Standard error and OTLP export work as before.

This example appends JSON lines to `shop.log`. The file gets DEBUG events, and
standard error stays at `info`.

```rust
use std::{fs::OpenOptions, sync::Arc, time::Duration};

use kelson_telemetry::{
    Config, init_with,
    tracing_subscriber::{Layer, filter::LevelFilter, fmt},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open("shop.log")?;
    let to_file = fmt::layer()
        .json()
        .with_writer(Arc::new(file))
        .with_filter(LevelFilter::DEBUG);

    let logs = init_with(Config::default(), [to_file.boxed()])?;
    tracing::debug!(target: "shop", "only in the file");
    tracing::info!(target: "shop", "in the file and on standard error");

    let _ = logs.flush_stderr(Duration::from_secs(1));

    Ok(())
}
```

`kelson_telemetry::tracing_subscriber` is the crate that `init_with` expects.
To use more of it, such as `EnvFilter`, add `tracing-subscriber` 0.3 to your
dependencies with the features you need.

Plan for these when you add a layer:

- Each layer filters for itself. `level` and `set_level` do not apply to it.
  Without a filter, it receives every level, including TRACE events of
  dependencies.
- It runs on the thread that logs, so a slow disk or socket slows that code.
  Hand slow output to another thread, for example with the non-blocking writer
  of `tracing-appender`.
- If you send logs over the network from another thread, filter out what that
  thread logs, such as the `hyper` targets. Otherwise each send creates more
  logs to send.
- The layer is never dropped. Keep a flush guard, such as the `WorkerGuard` of
  `tracing-appender`, outside the layer and drop it before the process exits.
  With `App`, hold it until the run returns.
- A panic in the layer reaches the code that logged. Before calling the
  layer's `on_event`, the subscriber tries to queue events that pass the
  standard error filter. A full queue drops the event. If a layer panics
  on the startup warning about unencrypted headers, `init_with` still
  returns the handle.
- Text formats add terminal color codes. Call `with_ansi(false)` for a file.

`ErrorLayer` from `tracing-error` does not work, nor do other layers that code
looks up through the subscriber. To send to an OpenTelemetry collector, use
[OTLP export](#export-telemetry) instead of a layer. With OTLP configured, a
`tracing-opentelemetry` layer panics when a span is created.

### Export telemetry

To send traces, metrics and logs over the OpenTelemetry Protocol (OTLP), add
`features = ["otlp"]` to the `kelson-telemetry` dependency above. Export starts
only when you also pass an `OtlpConfig`. By default the client sends binary
protobuf to the collector's HTTP receiver, usually on port 4318. For a receiver
that takes only gRPC, see [Send over gRPC](#send-over-grpc).

```rust
use std::time::Duration;

use kelson_telemetry::{Config, Error, OtlpConfig, init};

fn main() -> Result<(), Error> {
    let collector = OtlpConfig::new("shop", "http://localhost:4318").trace_sample_ratio(0.1);
    let handle = init(Config::default().otlp(collector))?;
    if let Some(meter) = handle.meter("shop") {
        let orders = meter.u64_counter("orders").build();
        let _span = tracing::info_span!("checkout").entered();
        orders.add(1, &[]);
        tracing::info!("order accepted");
    }

    let result = handle.shutdown();
    let _ = handle.flush_stderr(Duration::from_secs(1));

    result
}
```

The example samples root traces at a ratio of 0.1, so its trace may not be exported.
To see all three signals on the first run, omit `trace_sample_ratio(0.1)`.
The ratio applies to root traces and defaults to 1. Child spans follow their
parent. Log levels control standard error and exported logs. Even at `off`,
`span_enabled!` can return true at any level. Creating spans still evaluates
field expressions and can run `Debug` formatters. This includes spans from
dependencies. Sampled spans use queue space and send their fields to the
collector. Keep secrets out of logs and span fields.

HTTP requests served by `kelson-http` appear as spans named like
`GET /orders/{id}`. See the
[HTTP service guide](../http/service.md#request-and-response-limits).

With OTLP configured, `kelson.errors` counts `kelson_error::Error::report`
events that reach this subscriber. The axum adapter reports once per error
response. For other transports, call `report` once when returning the error.
Rendering alone does not count, and reporting twice counts twice.

The message of a report event is the error's `{:#}` text: every context,
then the log form of each cause, joined by `: `. The log form can be
shorter than the cause's own text. With `sqlx`, a database error stands
for the whole cause chain as its category and code. With `validator`, a
recognized validation failure is summarized. Empty causes are left out. Of a text
longer than 8 KiB the event keeps the first 8 KiB, cut on a character
boundary, and adds ` (truncated)` after them.

The counter skips reports made during field formatting, field recording or
OpenTelemetry suppression. Counting stops when shutdown starts.
Even at `off`, a matching event evaluates its fields and can send `code`,
`kind` and `transport` to the collector. Use fixed public values such as
`order.not_found`, `not_found` and `http`. Keep request IDs and secrets out
of these fields. Keep DEBUG events compiled in to count client errors.

In Tokio, run `init`, `shutdown` and `flush_stderr` with `spawn_blocking` and
await their results. Keep a handle and shut down after workers drain.
Dropping it does not flush pending exports. A slow or unreachable collector
can cause data loss. Shutdown waits up to ten seconds and leaves local
logging active.

Finish logging and reporting before thread-local destructors run, even at
`off`. A destructor that logs or reports after OpenTelemetry has destroyed
its thread-local context can abort the process.
See the [crate documentation](https://docs.rs/kelson-telemetry) for thread
lifetime constraints, environment conflicts and failure reporting.

#### Libraries that use the OpenTelemetry globals

Some libraries record spans and metrics through `opentelemetry::global`
instead of `tracing`. With `telemetry.otlp` set, `App` sends those to the
collector too. In standalone use, call `Handle::install_global` after `init`
and before the libraries start. This reaches libraries built on
`opentelemetry` 0.33. Another release line has globals of its own.

```rust
use std::time::Duration;

use kelson_telemetry::{Config, Error, OtlpConfig, init, opentelemetry::global};

fn main() -> Result<(), Error> {
    let collector = OtlpConfig::new("shop", "http://localhost:4318");
    let handle = init(Config::default().otlp(collector))?;
    handle.install_global();

    // A library records through the global providers.
    let charges = global::meter("payments")
        .u64_counter("payments.charges")
        .build();
    charges.add(1, &[]);

    let result = handle.shutdown();
    let _ = handle.flush_stderr(Duration::from_secs(1));

    result
}
```

- The install replaces tracer and meter providers that your code installed
  earlier, because OpenTelemetry does not say whether one is installed. To
  keep your own, install them afterwards. With `App`, do that in the service
  task or the preparation.
- A tracer or meter taken from the global before the install keeps the
  provider of that time, which records nothing by default. With `App`, take
  them in the service task or the preparation, not while you build the app or
  its router. With `App::http`, take them inside a handler.
- Global spans follow `trace_sample_ratio` and nest with entered `tracing`
  spans. `level` does not filter them.
- The install also sets the global propagator to W3C Trace Context and
  Baggage, so a library that injects trace headers through
  `opentelemetry::global` continues the trace. A propagator that you set before
  the install stays, unless it names no header fields.

A library that injects these headers also sends the current `baggage`,
including what an incoming request brought, so those values can reach services
that are not yours. To send trace context only, add
`opentelemetry_sdk = { version = "0.33", default-features = false, features = ["trace"] }`
to your dependencies and set its propagator. It stays whether you set it before
or after the install:

```rust
use opentelemetry_sdk::propagation::TraceContextPropagator;

global::set_text_map_propagator(TraceContextPropagator::new());
```

To send no trace headers, add this call after `handle.install_global()`. With
`App`, the path starts with `kelson::telemetry` instead of `kelson_telemetry`.

```rust
global::set_text_map_propagator(
    kelson_telemetry::opentelemetry::trace::noop::NoopTextMapPropagator::new(),
);
```

The no-op propagator names no header fields, so installation replaces it
if you set it earlier.
With `App`, "after the install" means in the service task or the preparation.

`App::http` has no place for code that must run after the install. To send no
trace headers or to keep your own providers there, use `App::run_prepared` and
serve the router yourself, as in
[Bind a listener before readiness](app.md#bind-a-listener-before-readiness).

#### Continue a trace with reqwest

With `kelson/otlp` enabled and `telemetry.otlp` set, call this from a
[request handler](../http/service.md) to pass the current trace to a trusted
service. Add `reqwest = "0.13"` and `opentelemetry-http = "0.33"`.

```rust
use kelson::telemetry::opentelemetry::global;
use opentelemetry_http::HeaderInjector;
use reqwest::{Client, Response, header::HeaderMap};

async fn prices(client: &Client, url: &str) -> reqwest::Result<Response> {
    let mut headers = HeaderMap::new();
    global::get_text_map_propagator(|p| p.inject(&mut HeaderInjector(&mut headers)));

    client.get(url).headers(headers).send().await
}
```

The receiver gets a `traceparent` header with the same trace ID. The default
propagator also forwards baggage. Use the
[trace-only propagator](#libraries-that-use-the-opentelemetry-globals)
above to leave it out.

#### Measure the job backlog

Attach a [journal](jobs.md#choose-where-to-keep-jobs) and enable OTLP as
above. In `App::run_with`, put this after starting the worker and before
passing `jobs` to the router. Add `tracing = "0.1"` for the warning.

```rust
if let Some(meter) = cx.meter("jobs") {
    let pending = meter.u64_gauge("jobs.pending").build();
    let age = meter.f64_gauge("jobs.oldest_age").with_unit("s").build();
    let app = jobs.clone();
    let service = cx.lifecycle().clone();
    cx.spawn("backlog", async move {
        let mut ticks = tokio::time::interval(std::time::Duration::from_secs(30));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                () = service.closed() => return Ok::<_, kelson::TaskError>(()),
                _ = ticks.tick() => {}
            }
            let rows = match app.subscriptions().await {
                Ok(rows) => rows,
                Err(error) => {
                    tracing::warn!(%error, "could not read the backlog");
                    continue;
                }
            };
            let oldest = rows.iter().filter_map(|row| row.oldest).min();
            let elapsed = oldest.and_then(|at| app.wall_time().duration_since(at).ok());
            pending.record(rows.iter().map(|row| row.pending).sum(), &[]);
            age.record(elapsed.unwrap_or_default().as_secs_f64(), &[]);
        }
    });
}
```

The gauges record immediately and every 30 seconds. They count unfinished
deliveries across subscriptions, including scheduled work, and measure seconds
since the oldest unfinished message was stored. An empty queue reports two zeros.
Each server sharing a PostgreSQL journal sees the same backlog, so do not
sum the servers. For final failures, watch for `kelson.delivery.dead` warnings
on `kelson::message`.

#### Collector address and headers

The exporter appends `/v1/traces`, `/v1/logs` and `/v1/metrics` to the
collector address. If the address has a path, they follow it: with
`https://collector.example/otlp`, traces go to
`https://collector.example/otlp/v1/traces`. Leave `/v1/traces` and the other
signal paths out of the address, or they appear twice. The address cannot hold
credentials, a query or a fragment. All three signals use this address and the
same headers, so a service that needs different headers for each signal is not
supported.

If the collector needs a key, send it as a header with `OtlpConfig::header`.
Values are not percent-decoded, so if a service gives a header in the
`OTEL_EXPORTER_OTLP_HEADERS` form, write `%20` and other escapes as the
characters they stand for. This program reads the whole `authorization` value
from `OTLP_AUTH`.

```rust
use std::time::Duration;

use kelson_telemetry::{Config, OtlpConfig, init};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let key = std::env::var("OTLP_AUTH")?;
    let collector =
        OtlpConfig::new("shop", "https://collector.example/otlp").header("authorization", key);
    let handle = init(Config::default().otlp(collector))?;
    tracing::info!("order accepted");
    let result = handle.shutdown();
    let _ = handle.flush_stderr(Duration::from_secs(1));
    result?;

    Ok(())
}
```

With `App`, put the headers in `kelson.toml`:

```toml
[telemetry]
otlp = "https://collector.example/otlp"

[telemetry.otlp_headers]
authorization = "Bearer ${file:/run/secrets/otlp_token}"
```

`${file:/run/secrets/otlp_token}` is replaced with the contents of that file when
settings load, and loading fails if the file cannot be read. Use
`${OTLP_TOKEN}` to take the token from an environment variable instead; see
[configuration](config.md#refer-to-variables-and-files). `KELSON__` variable
names cannot contain hyphens, so set a header such as `x-api-key` in
`kelson.toml`.

Startup fails on a malformed name or value and on a header that frames the
request, such as `content-type` or `host`. The error leaves out the value.
Startup also fails if `OTEL_EXPORTER_OTLP_HEADERS` or one of its
signal-specific variants has a nonempty value. A collector can echo header
values in transport diagnostics or SDK logs.

Plain HTTP sends header values unencrypted, so use HTTPS unless you trust the
network. When headers go over HTTP to a host other than `localhost`, a name
under `.localhost` or a loopback address, startup warns on
`kelson::telemetry::export`. Standard error shows the warning only if the
filter enables WARN for that target. Both `off` and `shop=info` hide it.

For a non-success HTTP response, the `kelson::telemetry::export` warning
includes the status even if the body is incomplete. A 401 or 403 usually
means a missing or wrong key, and a 404 a wrong path. If the last metrics
export fails, `shutdown` returns an error, and an `App` run ends with it.
For traces and logs, check the warnings even if `shutdown` succeeds.

#### Send over gRPC

A collector that takes gRPC usually listens on port 4317. Add
`features = ["otlp-grpc"]` to the `kelson-telemetry` dependency, or to `kelson`
for an `App`. With `App`, select the protocol in `kelson.toml`.

```toml
[telemetry]
otlp = "http://localhost:4317"
otlp_protocol = "grpc"
```

`otlp_protocol` takes the words of `OTEL_EXPORTER_OTLP_PROTOCOL`: `grpc`, or
`http/protobuf`, which is the default. The variable itself is not read. In a
build without the feature, `grpc` fails at startup with an error that names the
feature.

In standalone use, call `OtlpConfig::protocol`.

```rust
use std::time::Duration;

use kelson_telemetry::{Config, OtlpConfig, OtlpProtocol, init};

fn main() -> Result<(), kelson_telemetry::Error> {
    let collector = OtlpConfig::new("shop", "http://localhost:4317").protocol(OtlpProtocol::Grpc);
    let handle = init(Config::default().otlp(collector))?;
    tracing::info!("order accepted");
    let result = handle.shutdown();
    let _ = handle.flush_stderr(Duration::from_secs(1));

    result
}
```

The address cannot have a path. Headers are sent as gRPC metadata, and names
that start with `grpc-` or end with `-bin` are rejected. The gRPC client
appends `tonic/<version>` to a custom `User-Agent`. For an `https` address,
the client verifies the certificate as it does over HTTP, with the platform's
trusted roots.

A failed export logs `OTLP gRPC export failed` with the gRPC code, such as
`Unauthenticated` for a refused key.

## Operator events

When the controller counts at least one permit after the drain deadline expires,
`App` logs `kelson.shutdown.deadline_elapsed` at ERROR on `kelson::app`.
Use that name in alerts and queries. It appears as the OpenTelemetry log
record's name and as an `event_name` attribute. JSON output includes it
under `fields`. A filter, a full standard error queue, a forced exit or a
failing subscriber can drop the event.

A tracing subscriber must not panic in its callbacks or when dropped.
A subscriber or waker panic can fail the task that logged an event or
released a permit. A panic that escapes a destructor while another panic
unwinds can abort the process.

HTTP catches panics during request dispatch and when building the final
response, including panics from a custom renderer. During lifecycle shutdown,
Kelson catches panics when dropping the clock's sleep future. A panic while
polling that future propagates to the caller polling shutdown.

The event carries two integers. `timeout_ms` gives the configured drain timeout
in milliseconds. `in_flight` counts the permits still held just before the
controller requested cancellation, including the service task's own permit
while that task still runs. If the last permit is released before the count,
the drain succeeds and `App` logs no event. A counted task can finish before
it receives the cancellation request.

`kelson.shutdown.deadline_elapsed` covers the drain deadline only. Running
out of the total shutdown budget logs no event of its own and returns
`RunError::ShutdownDeadline`. Both can happen in one shutdown: when work
outlasts the drain deadline and then the wait for its task outlasts the
total budget, the drain overrun logs this event and the run returns both
errors in `RunError::Multiple`.
