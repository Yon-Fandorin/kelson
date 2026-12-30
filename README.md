# kelson

[![crates.io](https://img.shields.io/crates/v/kelson.svg)](https://crates.io/crates/kelson)
[![docs.rs](https://img.shields.io/docsrs/kelson)](https://docs.rs/kelson)

Kelson is a set of Rust libraries for building services on Tokio and axum.
`kelson::App` loads settings, starts logging and shuts down gracefully. Every
library also works without it, so you can add only the ones you need.

## Features

- **HTTP:** axum routes with health checks, request limits and graceful shutdown
- **HTTP client:** token renewal, retries and rate limits for outgoing requests
- **Errors:** stable error codes that become HTTP and JSON-RPC responses without
  exposing internal details
- **Background jobs:** retries, schedules and cancellation, kept in memory, SQLite
  or PostgreSQL
- **Settings:** TOML, YAML or JSON files and environment variables, validated at
  startup
- **Secrets:** `SecretString` hides passwords and tokens in `Debug` output
- **Observability:** logs, and traces and metrics over OpenTelemetry
- **More:** JSON-RPC, translations, atomic file writes and file locks

## Example

With Rust 1.101 or later, run `cargo new --bin greeter` and `cd greeter`.
Replace the empty `[dependencies]` section in `Cargo.toml` with the following.

```toml
[dependencies]
kelson = { version = "0.1", features = ["http"] }
tokio = { version = "1", features = ["macros", "rt"] }
```

Replace `src/main.rs` with this code.

```rust
use kelson::{
    App, RunError,
    http::{Http, axum::{Router, extract::Path, routing::get}},
};

async fn hello(Path(name): Path<String>) -> String {
    format!("Hello, {name}!")
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), RunError> {
    let routes = Router::new().route("/hello/{name}", get(hello));

    App::new("greeter").http(Http::new(routes)).run().await
}
```

Set the address in `kelson.toml` and start the service with `cargo run`.

```toml
[listen]
http = "127.0.0.1:8080"
```

```console
$ curl http://127.0.0.1:8080/hello/Ada
Hello, Ada!
```

Press Ctrl+C once to stop. By default, the service gives accepted requests
up to 30 seconds to finish.

## Getting started

To start with a working project, generate a [local app](docs/guides/templates/local-app.md)
or an [HTTP service with a job queue](docs/guides/templates/service.md).
Install cargo-generate once, then choose one of the two templates.

```sh
cargo install cargo-generate --locked
cargo generate --git https://github.com/Yon-Fandorin/kelson --tag v0.1.0 templates/local-app --name desk-demo
cargo generate --git https://github.com/Yon-Fandorin/kelson --tag v0.1.0 templates/service --name report-demo
```

To add individual features, follow these guides.

- [Build an HTTP service](docs/guides/http/service.md)
- [Call an HTTP API](docs/guides/http/client.md)
- [Run background jobs](docs/guides/service/jobs.md)
- [Return errors to callers](docs/guides/service/errors.md)
- [Load settings](docs/guides/service/config.md)
- [Keep secrets out of debug output](crates/secret/README.md)

See [all guides](docs/guides/README.md) for JSON-RPC, databases, telemetry and more.

## Crates

| Crate | Use it for |
| --- | --- |
| [`kelson`](crates/kelson) | Starting and stopping a service |
| [`kelson-http`](crates/http) | Serving axum routes |
| [`kelson-http-client`](crates/http-client) | Calling HTTP APIs with token renewal, retries and rate limits |
| [`kelson-error`](crates/error) | Errors with stable codes |
| [`kelson-message`](crates/message) | Background jobs and events |
| [`kelson-config`](crates/config) | Settings |
| [`kelson-secret`](crates/secret) | Nonempty strings that hide their contents in `Debug` output |
| [`kelson-telemetry`](crates/telemetry) | Logs, traces and metrics |
| [`kelson-lifecycle`](crates/lifecycle) | Graceful shutdown and concurrency limits |
| [`kelson-jsonrpc`](crates/jsonrpc) | JSON-RPC messages and concurrent calls over NDJSON or WebSockets |
| [`kelson-websocket`](crates/websocket) | WebSocket text and JSON messages on Tokio and in browsers |
| [`kelson-ipc`](crates/ipc) | Standard I/O, child processes and same-user Unix sockets |
| [`kelson-auth`](crates/auth) | Checking local callers and browser origins |
| [`kelson-i18n`](crates/i18n) | Translations |
| [`kelson-format`](crates/format) | Reading and writing JSON, TOML and YAML |
| [`kelson-fs`](crates/fs) | Atomic writes, private files and file locks |
| [`kelson-time`](crates/time) | Deadlines and a fake clock for tests |

`kelson-macros` holds the macros that other crates re-export, so you do not need to add
it yourself. The API of each crate is on docs.rs, for example
[docs.rs/kelson-http](https://docs.rs/kelson-http).

## Versions

Kelson requires Rust 1.101 or later. All crates share one version. While it is `0.x`, a
new minor version can break compatibility, and [CHANGELOG.md](CHANGELOG.md) describes how
to migrate.

## Contributing

Bug reports, ideas and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md)
explains how to start. Report security problems as [SECURITY.md](SECURITY.md) describes.

## License

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE) or the
[MIT license](LICENSE-MIT) at your option.
