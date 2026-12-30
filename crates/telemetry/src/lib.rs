#![cfg_attr(docsrs, feature(doc_cfg))]

//! Install a process-wide [`tracing`] subscriber once, before starting workers.
//! Logs go to standard error, leaving standard output free for the application.
//!
//! ```
//! use std::time::Duration;
//!
//! use kelson_telemetry::{Config, Format, init};
//!
//! let logs = init(Config::default().format(Format::Json).level("warn,shop=info"))?;
//! tracing::info!(target: "shop", "ready");
//!
//! logs.set_level("warn,shop=debug")?;
//! tracing::debug!(target: "shop", orders = 3, "batch complete");
//!
//! let _ = logs.flush_stderr(Duration::from_secs(1));
//! # Ok::<(), kelson_telemetry::Error>(())
//! ```
//!
//! A separate thread writes to standard error, so a blocked pipe cannot stall
//! the code that logs. The queue holds up to 1024 events. When it fills,
//! the subscriber drops the standard error copy of each new event. OTLP
//! export continues independently.
//!
//! Call [`Handle::flush_stderr`] before exiting to give the writer time to
//! process queued events. The example waits up to one second and ignores
//! a failed flush. Even a successful flush cannot guarantee delivery.
//! Returning normally from `main` can lose the last logs. Dropping a handle
//! does not wait for the standard error writer.
//!
//! [`Config::default`] selects [`Format::Pretty`] and `info`. Pass the level
//! from your application's settings. This crate does not read `RUST_LOG` or
//! install a logger for the `log` crate. A thread-local subscriber still takes
//! precedence over the global one.
//!
//! # Adding a layer
//!
//! [`init_with`] passes spans and events to `tracing-subscriber` layers of yours
//! as well, such as one that writes a file. Each layer filters for itself, and
//! standard error keeps the configured level.
//!
//! # Optional OTLP export
//!
//! Enable the `otlp` feature and pass an `OtlpConfig` to send all three signals.
//! Without that setting no exporter starts. By default the client sends binary
//! protobuf over HTTP, so use the collector's OTLP/HTTP receiver (usually port
//! 4318). It skips proxies and redirects, and verifies HTTPS with the platform's
//! trusted roots. For a collector that takes gRPC, see "Send over gRPC" below.
//!
//! ```no_run
//! # #[cfg(feature = "otlp")]
//! # fn run() -> Result<(), kelson_telemetry::Error> {
//! use std::time::Duration;
//!
//! use kelson_telemetry::{Config, OtlpConfig, init};
//!
//! let collector = OtlpConfig::new("shop", "http://localhost:4318").trace_sample_ratio(0.1);
//! let handle = init(Config::default().otlp(collector))?;
//! if let Some(meter) = handle.meter("shop") {
//!     let orders = meter.u64_counter("orders").build();
//!     let _span = tracing::info_span!("checkout").entered();
//!     orders.add(1, &[]);
//!     tracing::info!("order accepted");
//! }
//!
//! let result = handle.shutdown();
//! let _ = handle.flush_stderr(Duration::from_secs(1));
//!
//! result
//! # }
//! ```
//!
//! The example samples root traces at a ratio of 0.1, so its trace may not be exported.
//! To see all three signals on the first run, omit `trace_sample_ratio(0.1)`;
//! the default ratio is 1.
//!
//! Run `init`, `shutdown` and `flush_stderr` on a blocking thread. In Tokio, use
//! `tokio::task::spawn_blocking` and await the result. Keep a handle until
//! all workers have drained and spans have closed. Dropping the last handle
//! leaves the subscriber active and gives up the ability to flush it.
//!
//! What libraries record through OpenTelemetry's global providers is exported only after
//! `Handle::install_global`, which also sets the global propagator.
//!
//! ## Collector address and headers
//!
//! The exporter appends `/v1/traces`, `/v1/logs` and `/v1/metrics` to the
//! collector address. If the address has a path, they follow it: with
//! `https://collector.example/otlp`, traces go to
//! `https://collector.example/otlp/v1/traces`. Leave `/v1/traces` and the other
//! signal paths out of the address, or they appear twice. The address cannot
//! hold credentials, a query or a fragment.
//!
//! If the collector needs a key or a tenant name in a header, add it with
//! `OtlpConfig::header`. Every request carries the values as given, except that
//! gRPC appends `tonic/<version>` to `User-Agent`. `init` rejects a malformed
//! name or value and a header that frames the request, such as `content-type`
//! or `host`. The configuration's `Debug` output and setup errors omit header values.
//! A collector can echo those values in transport diagnostics or SDK logs.
//!
//! ```no_run
//! # #[cfg(feature = "otlp")]
//! # fn run(key: String) -> Result<(), kelson_telemetry::Error> {
//! use kelson_telemetry::{Config, OtlpConfig, init};
//!
//! let collector =
//!     OtlpConfig::new("shop", "https://collector.example/otlp").header("authorization", key);
//! let handle = init(Config::default().otlp(collector))?;
//! # handle.shutdown()
//! # }
//! ```
//!
//! Plain HTTP sends header values unencrypted, so use HTTPS unless you trust
//! the network. When headers go over HTTP to a host other than `localhost`, a
//! name under `.localhost` or a loopback address, `init` warns on
//! `kelson::telemetry::export`. Standard error shows it only if the filter
//! enables WARN for that target.
//!
//! ## Send over gRPC
//!
//! For a collector that takes gRPC (usually port 4317), enable the `otlp-grpc`
//! feature and select the protocol. Give the address without a path.
//!
//! ```no_run
//! # #[cfg(feature = "otlp-grpc")]
//! # fn run() -> Result<(), kelson_telemetry::Error> {
//! use kelson_telemetry::{Config, OtlpConfig, OtlpProtocol, init};
//!
//! let collector = OtlpConfig::new("shop", "http://localhost:4317").protocol(OtlpProtocol::Grpc);
//! let handle = init(Config::default().otlp(collector))?;
//! # handle.shutdown()
//! # }
//! ```
//!
//! Headers are sent as gRPC metadata, and `init` also rejects names that start
//! with `grpc-` or end with `-bin`. The crate runs the connections on a thread of
//! its own, so the application needs no Tokio runtime.
//!
//! For an `https` address, the client verifies the certificate as it does over
//! HTTP, with the platform's trusted roots.
//!
//! ## Response errors
//!
//! With OTLP configured, `kelson_error::Error::report` increments the
//! `kelson.errors` counter in the `kelson-telemetry` scope. The axum adapter
//! calls it once per error response. Other transports should report once when
//! returning the error. Rendering alone does not count. Reporting twice counts
//! twice, regardless of whether the client received the response.
//!
//! Reserve this counter name in that scope and the `kelson::error` target
//! for response errors. Any native event on that exact target counts if
//! `error.code`, `error.kind` and `transport` each occur once as a nonempty
//! string. Values recorded with `%` or `?` do not qualify. The counter uses
//! only `code`, `kind` and `transport`. Keep them public and use a small,
//! fixed vocabulary. The SDK can group excess combinations into an overflow
//! series. Monitor that series for unexpected growth in attribute combinations.
//! The subscriber suppresses nested diagnostics while updating the counter.
//!
//! Even with logs off and trace sampling at zero, matching events evaluate
//! field expressions and can send these attributes. The counter ignores the
//! message and stops when shutdown starts. Reports racing with shutdown can be
//! lost even if they appear in local logs.
//!
//! Only events that reach this subscriber count. It skips reports made while
//! it formats or records fields or while OpenTelemetry suppresses telemetry.
//! Keep DEBUG enabled at compile time for client errors. Avoid
//! `Dispatch::none()` around the first report. With a single registered
//! dispatcher, tracing can cache that callsite as disabled for later reports.
//! Use a registered thread-local subscriber if you need to route reports
//! elsewhere temporarily.
//!
//! ## Export diagnostics
//!
//! To prevent feedback, export skips SDK and transport targets, including
//! their `::` descendants. This also affects application traffic logged under
//! `hyper`, `hyper_util`, `h2`, `reqwest`, `rustls`, `rustls_platform_verifier`,
//! `want`, `tokio` and `mio`. Use an application target for request spans.
//! Their local logs still follow the filter and may include sensitive data.
//!
//! The collector can be offline at startup. Bounded queues can drop data.
//! HTTP requests time out after three seconds. For each signal, the first
//! HTTP failure after startup or a success and the following recovery use the
//! local `kelson::telemetry::export` target at WARN and INFO. They follow the
//! local filter. For a non-success response, the event includes the HTTP status
//! in `status` even if the body is incomplete. A successful response whose body
//! times out or exceeds 4 MiB can fail without a status field. A 401 or 403 usually
//! means a missing or wrong key, and a 404 a wrong path in the address.
//! These messages do not report partial acceptance or queue drops.
//!
//! Over gRPC, the client allows three seconds to connect and another three
//! seconds to receive response headers. Each attempt, including any connection
//! setup and the response trailers, has a six-second limit. A response over
//! 4 MiB fails as it does over HTTP. The failure event says
//! `OTLP gRPC export failed` and has the gRPC code in `error`. It is reported
//! once the SDK gives up on a batch, while over HTTP the first failed request
//! is reported.
//!
//! ## Environment
//!
//! An explicit collector overrides OTLP endpoint, protocol and timeout
//! variables. The service name and root sampler come from the supplied
//! configuration. The exporter ignores `OTEL_RESOURCE_ATTRIBUTES` and sends
//! uncompressed data even when `OTEL_EXPORTER_OTLP_COMPRESSION` is set.
//!
//! Remove `OTEL_EXPORTER_OTLP_HEADERS` and its signal-specific
//! variants before starting the process, and set headers with
//! `OtlpConfig::header`. The variables could send credentials to the wrong
//! collector. `OTEL_SDK_DISABLED=true` also conflicts with explicit export.
//!
//! Empty header, queue, batch and interval variables count as unset.
//! For both `OTEL_BSP_` and `OTEL_BLRP_`, queue and batch sizes
//! (`MAX_QUEUE_SIZE`, `MAX_EXPORT_BATCH_SIZE`) must be 1 through 1,000,000.
//! `SCHEDULE_DELAY` under either prefix and `OTEL_METRIC_EXPORT_INTERVAL`
//! must be 1 through 4,294,967,295 milliseconds. Other SDK settings such as
//! span attribute limits follow the OpenTelemetry SDK.
//!
//! # Logs and spans
//!
//! The level filter applies to standard error and, with OTLP configured, to
//! exported logs. On stderr, `Pretty` starts its scope at the explicit event
//! parent if the formatter can find it and falls back to the currently
//! entered span. JSON selects `span` the same way. The `spans` list follows
//! the hierarchy of the currently entered span.
//!
//! With OTLP configured, the trace layer receives spans at every level,
//! including dependency spans. Even at `off`, span fields may leave the
//! process and span creation still costs work. Avoid sensitive attributes.
//! An enabled callsite need not produce visible output. Events are exported
//! as logs, never copied into span events. OTLP logs use the active
//! OpenTelemetry context for trace correlation. Setting an explicit event
//! parent alone leaves that context unchanged. Spans can inherit a remote
//! parent from the active OpenTelemetry context. For example, `kelson-http`
//! attaches the incoming W3C trace context when it creates the request span.
//! This subscriber does not support `OpenTelemetrySpanExt`. Error events do
//! not change the status of the current span.
//!
//! # Field formatting and thread teardown
//!
//! While a layer formats or records a field, it suppresses nested events
//! and span updates. The direct constructors `Span::new`, `Span::new_root` and
//! `Span::child_of` skip the enabled check performed by span macros. During field
//! handling, these constructors share the ID of an empty root span created at
//! installation. When OTLP is absent, direct constructors at a level that no
//! output wants share that ID too. The subscriber ignores entries, field updates
//! and follows-from links for the root and excludes it from trace export. On
//! standard error, events that name it as their parent fall back to the current
//! visible span. The root is omitted from child scopes. Keep span guards outside
//! field formatters.
//!
//! Close spans outside `tracing::dispatcher::get_default` callbacks. Closing
//! a child needs another dispatcher lookup, which can lose its parent inside
//! a nested lookup.
//!
//! Finish instrumentation before thread-local destructors run. Logging and
//! reporting from these destructors are unsupported even at `off`.
//! Events can be discarded. Accessing a destroyed OpenTelemetry context can
//! abort the process. For example, this can happen if a thread uses
//! `Context::current()` directly and first logs from a destructor registered
//! before that call.

// Run the package README examples.
#![cfg_attr(doctest, doc = include_str!("../README.md"))]

mod config;
mod error;
mod handle;
#[cfg(feature = "otlp")]
mod otlp;
mod startup;
mod subscriber;

/// Re-exports the crate whose `Meter` [`Handle::meter`] returns and whose global
/// providers [`Handle::install_global`] sets. Other release lines have separate globals.
#[cfg(feature = "otlp")]
pub use opentelemetry;
/// Re-exports the crate whose `Layer` [`init_with`] takes.
pub use tracing_subscriber;

#[cfg(feature = "otlp")]
pub use self::otlp::{OtlpConfig, OtlpProtocol};
pub use self::{
    config::{Config, Format, check_level},
    error::Error,
    handle::Handle,
    startup::{init, init_with},
};
