# kelson

Rust libraries for building services. Each crate works on its own.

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

## License

Choose either the [MIT license](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE).
