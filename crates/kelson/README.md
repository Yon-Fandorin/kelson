# kelson

A Rust service kit: settings, logging and graceful shutdown, built from
standalone crates. `kelson::App` loads settings, starts logging and shuts your
service down gracefully on Ctrl+C or SIGTERM (Ctrl+Break on Windows).

## A minimal service

```toml
[dependencies]
kelson = "0.1"
tokio = { version = "1", features = ["macros", "rt"] }
```

```rust,no_run
use kelson::{App, RunError};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    let result = App::new("shop")
        .run_with(|cx| async move {
            // Work here until shutdown stops accepting new work.
            cx.closed().await;

            Ok(())
        })
        .await;

    match result {
        Err(RunError::Forced) => std::process::exit(130),
        other => other,
    }
}
```

Settings come from an optional `kelson.toml` in the working directory and from
`KELSON__` environment variables. `configure` can give them your own name or
path, as in `.configure(|config| config.name("shop"))`, which reads `shop.toml`
and `SHOP__` variables. Register sections of your own with `config_section`. To
write logs to a file or elsewhere as well, pass a `tracing-subscriber` layer to
`log_layer`.

## Background tasks

Call `cx.spawn` from `run_with` or either stage of `run_prepared`. A successful
background task leaves the service running. An error or panic logs the task
name and failure and starts shutdown. The main task starts shutdown whenever
it returns. After a shutdown request, even after the run, `spawn` drops the
future without polling it and logs a warning.

The app waits for all these tasks. A loop should wait for `cx.closed()` alongside
its work so it can finish before the deadline. A cloned lifecycle handle gets
the same signal. This example also uses Tokio's `time` feature.

```rust,no_run
use std::time::Duration;

use kelson::{App, RunError, TaskError};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    App::new("shop")
        .run_with(|cx| async move {
            let handle = cx.lifecycle().clone();
            cx.spawn("heartbeat", async move {
                let mut ticks = tokio::time::interval(Duration::from_secs(30));
                loop {
                    tokio::select! {
                        () = handle.closed() => return Ok::<_, TaskError>(()),
                        _ = ticks.tick() => println!("still running"),
                    }
                }
            });

            cx.closed().await;

            Ok(())
        })
        .await
}
```

## Things to know

- Run one `App` per process. To restart it, start a new process.
- A second shutdown signal makes the run return `RunError::Forced`. Exit the
  process when you see it, as the example does, because returning from `main`
  can still wait for blocking work.
- `App::http` serves HTTP/1 without TLS on the address in `listen.http`. It also
  accepts cleartext HTTP/2 if any dependency enables `hyper-util/http2`,
  including through `axum/http2`. WebSocket upgrades require HTTP/1.1.
- kelson requires Rust 1.101 or later.

## Features

| Feature | Adds |
| --- | --- |
| `http` | `App::http`, which serves an axum router |
| `websocket` | WebSocket upgrades on HTTP/1.1 GET routes. Turns on `http` |
| `i18n` | `kelson::i18n` with `texts!`, `t!` and `t_parts!`, and `Http::texts` with `http` |
| `otlp` | Export of traces, metrics and logs to an OpenTelemetry collector |
| `otlp-grpc` | The same export over gRPC. Turns on `otlp` |
| `yaml` | Settings files in YAML, such as `config.file("app.yaml")` in `configure` |
| `json` | Settings files in JSON, such as `config.file("app.json")` in `configure` |

## Crates

`App` is built from `kelson-config`, `kelson-telemetry` and `kelson-lifecycle`,
re-exported as `kelson::config`, `kelson::telemetry` and `kelson::lifecycle`.
With `http`, `kelson::http` is `kelson-http`, and with `i18n`, `kelson::i18n` is
`kelson-i18n`. With `websocket`, extract `kelson::http::websocket::Upgrade`.
Its callback receives a `WebSocket<Upgraded>` and a lifecycle handle.
Import both socket types from `kelson::http::websocket`.

For your own JSON types, add `kelson-websocket` with its `json` feature and call
`recv_json` and `send_json` on the socket. To make JSON-RPC calls, add
`kelson-jsonrpc` with its `websocket` feature and pass the socket to
`Connection::from_websocket` inside the callback.

| Crate | Use it for |
| --- | --- |
| [`kelson-config`] | Layered TOML, YAML or JSON files and environment settings with validation |
| [`kelson-secret`] | Nonempty strings that hide their contents in `Debug` output |
| [`kelson-telemetry`] | `tracing` output and optional OTLP export |
| [`kelson-lifecycle`] | Admitting work and waiting for it at shutdown |
| [`kelson-http`] | axum routes with health probes and safe error bodies |
| [`kelson-http-client`] | Calling HTTP APIs with token renewal, retries and rate limits |
| [`kelson-i18n`] | Choosing a language and translating texts |
| [`kelson-error`] | Errors with stable codes, translations and HTTP Problem Details |
| [`kelson-jsonrpc`] | JSON-RPC 2.0 messages, error responses and connections |
| [`kelson-websocket`] | WebSocket text and JSON messages on Tokio and in browsers |
| [`kelson-ipc`] | Standard I/O, child processes and same-user Unix sockets |
| [`kelson-message`] | Typed commands, events and requests with in-memory, SQLite and PostgreSQL queues |
| [`kelson-fs`] | Atomic writes, private files and file locks |
| [`kelson-format`] | Reading and writing JSON, TOML and YAML |
| [`kelson-auth`] | Loopback, browser origin and socket peer checks |
| [`kelson-time`] | Deadlines and wall time, with `testkit::FakeClock` under the `testkit` feature |
| [`kelson-macros`] | The macros behind `kelson-error`, `kelson-i18n` and `kelson-message` |

[`kelson-auth`]: https://docs.rs/kelson-auth
[`kelson-config`]: https://docs.rs/kelson-config
[`kelson-error`]: https://docs.rs/kelson-error
[`kelson-format`]: https://docs.rs/kelson-format
[`kelson-fs`]: https://docs.rs/kelson-fs
[`kelson-http`]: https://docs.rs/kelson-http
[`kelson-http-client`]: https://docs.rs/kelson-http-client
[`kelson-i18n`]: https://docs.rs/kelson-i18n
[`kelson-ipc`]: https://docs.rs/kelson-ipc
[`kelson-jsonrpc`]: https://docs.rs/kelson-jsonrpc
[`kelson-lifecycle`]: https://docs.rs/kelson-lifecycle
[`kelson-macros`]: https://docs.rs/kelson-macros
[`kelson-message`]: https://docs.rs/kelson-message
[`kelson-secret`]: https://docs.rs/kelson-secret
[`kelson-telemetry`]: https://docs.rs/kelson-telemetry
[`kelson-time`]: https://docs.rs/kelson-time
[`kelson-websocket`]: https://docs.rs/kelson-websocket

## Documentation

- [API documentation](https://docs.rs/kelson)
- [Service lifecycle guide](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/app.md)
- [HTTP service guide](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/http/service.md)
- [Generate a local app](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/templates/local-app.md)
- [All guides](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/README.md)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
