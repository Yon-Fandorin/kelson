# Guides

Use Rust 1.101 or later. To generate a project, install cargo-generate once
and choose a template. Run `cargo run` in the directory it creates.

```sh
cargo install cargo-generate --locked
cargo generate --git https://github.com/Yon-Fandorin/kelson --tag v0.1.0 templates/local-app --name desk-demo
cargo generate --git https://github.com/Yon-Fandorin/kelson --tag v0.1.0 templates/service --name report-demo
```

| Task | Guide |
| --- | --- |
| Generate a local app and change its settings | [Local app](templates/local-app.md) |
| Generate an HTTP service that keeps jobs across restarts | [Service template](templates/service.md) |
| Exchange text or JSON over a WebSocket | [WebSocket messages](../../crates/websocket/README.md) |
| Exchange bytes with a child process or Unix socket | [Local streams](../../crates/ipc/README.md) |
| Make JSON-RPC calls over a byte stream or WebSocket | [JSON-RPC connections](rpc/json-rpc.md) |
| Serve axum routes, limit requests and check readiness | [HTTP service](http/service.md) |
| Call an API, renew tokens and read event streams | [HTTP client](http/client.md) |
| Choose a language and translate texts | [Translations](../../crates/i18n/README.md) |
| Send live updates to a browser | [Server-sent events](http/live-updates.md) |
| Queue work, schedule reports and retry failures | [Background jobs](service/jobs.md) |
| Restrict HTTP requests and check socket peers | [Local access](auth/local.md) |
| Send work between services | [Several services](service/several-services.md) |
| Configure startup and graceful shutdown | [Service lifecycle](service/app.md) |
| Limit concurrent work and drain accepted requests | [Shutdown and concurrency limits](service/lifecycle.md) |
| Load settings from files and the environment | [Configuration](service/config.md) |
| Keep passwords and tokens out of debug output | [Secret strings](../../crates/secret/README.md) |
| Read and write JSON, TOML and YAML | [Text formats](../../crates/format/README.md) |
| Save private state and coordinate writers | [Local files](service/files.md) |
| Connect to PostgreSQL, migrate tables and close the pool | [PostgreSQL with SQLx](service/database.md) |
| Return errors to callers | [Application errors](service/errors.md) |
| Trace requests and measure the job backlog | [Logs, traces and metrics](service/telemetry.md) |
| Test a deadline with a fake clock | [Clocks and deadlines](service/time.md) |

## Run the repository examples

Clone the repository to run examples with `cargo run -p`.

```sh
git clone --branch v0.1.0 https://github.com/Yon-Fandorin/kelson
cd kelson
```

Run the [service example](../../crates/kelson/examples/service.rs) from the repository root.

```sh
cargo run -p kelson --example service
```

When you see `ready`, press Ctrl+C once. The service finishes the work it accepted
and exits after logging `work complete`.
