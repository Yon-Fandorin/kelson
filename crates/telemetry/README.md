# kelson-telemetry

`tracing` output with log levels you can change at runtime, and optional OTLP
export. Logs go to standard error as readable text or JSON. With the `otlp`
feature and an `OtlpConfig`, traces, metrics and logs also go to an
OpenTelemetry collector.

`kelson::App` reads `RUST_LOG` and calls `init_with` for you. In a standalone
binary, pass the level to `init` before starting workers.

```toml
[dependencies]
kelson-telemetry = "0.1"
tracing = "0.1"
```

```rust
use std::time::Duration;

use kelson_telemetry::{Config, Error, Format, init};

fn main() -> Result<(), Error> {
    let logs = init(Config::default().format(Format::Json).level("warn,shop=info"))?;
    tracing::info!(target: "shop", "ready");

    // The level can change while the service runs.
    logs.set_level("warn,shop=debug")?;
    tracing::debug!(target: "shop", orders = 3, "batch complete");

    let _ = logs.flush_stderr(Duration::from_secs(1));

    Ok(())
}
```

When you record a `dyn std::error::Error` as `error`, the log includes the
messages of its sources, which JSON puts in `error.sources`. They can contain
submitted values. Use `error = %error` to log only the error's `Display` text.

To send logs to a file or elsewhere as well, call `init_with` with a list of
`tracing-subscriber` layers instead of `init`. `kelson::App` takes each layer in
`App::log_layer`. A layer has its own filter, so the level above does not
apply to it. The
[guide](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/telemetry.md#add-a-layer)
has a file example and lists what a layer must handle.

## Limits

- `init` installs the global `tracing` subscriber, so it works once per process
  and fails if another subscriber is already there.
- A background thread writes to standard error through a queue of 1024 events.
  While the queue is full, new events are dropped from standard error. Call
  `flush_stderr` before the process exits.
- With OTLP configured, also call `shutdown` on the handle before
  `flush_stderr`, or pending exports can be lost. In Tokio, run `init`,
  `shutdown` and `flush_stderr` with `spawn_blocking`. `kelson::App` calls
  `shutdown` for you.
- Neither `init` nor `init_with` reads `RUST_LOG` or installs a bridge for `log`.
- OTLP export uses HTTP with protobuf by default, usually on port 4318. For
  gRPC, enable `otlp-grpc`, select `OtlpProtocol::Grpc` and give the collector
  address without a path.
- If the collector needs a key, send it with `OtlpConfig::header`. Plain HTTP
  sends it unencrypted.

## Features

| Feature | Adds |
| --- | --- |
| `otlp` | Export to an OTLP/HTTP collector |
| `otlp-grpc` | Export over gRPC, with tonic. Turns on `otlp` |

## Documentation

- [API documentation](https://docs.rs/kelson-telemetry)
- [Logs, traces and metrics guide](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/telemetry.md)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
