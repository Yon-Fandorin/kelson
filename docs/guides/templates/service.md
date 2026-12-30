# Create a service with a job queue

[All guides](../README.md)

Use Rust 1.101 or later and [cargo-generate](https://github.com/cargo-generate/cargo-generate).

```sh
cargo install cargo-generate --locked
cargo generate --git https://github.com/Yon-Fandorin/kelson --tag v0.1.0 templates/service --name report-demo
cd report-demo
cargo run
```

When you see `HTTP listening`, open a second terminal. Submit a report for
account 7. The server stores the job in SQLite and returns 202 with its ID.

```sh
url=http://127.0.0.1:8080
id=$(curl -fsS -X POST "$url/reports/7")
curl -fsS "$url/jobs/$id"
```

The job stays `pending` for five seconds. To try a restart, press Ctrl+C
in the first terminal during that time and run `cargo run` again. Keep
`journal.dir` in `kelson.toml` unchanged. Repeat the last curl command
with the same ID. The first attempt simulates a temporary failure, so
you may see `retrying` before `succeeded`.

Press Ctrl+C to stop both HTTP and the worker. To change the port, edit
`listen.http` and the URL. Keep the address on loopback.

Before adding real jobs, stop the app and delete the trial `state` directory.
Replace the sample command and handler in [jobs.rs](../../../templates/service/src/jobs.rs)
and remove the simulated failure. Register the handler in `prepare` in
[server.rs](../../../templates/service/src/server.rs). In
[routes.rs](../../../templates/service/src/routes.rs), use `send` instead of
`send_after` to start jobs immediately. Update the tests in `src/jobs/tests.rs`
and `src/routes/tests.rs` to match.
A job can run again after a crash, so make its effects safe to repeat.
See [background jobs](../service/jobs.md) and [service shutdown](../service/app.md).
