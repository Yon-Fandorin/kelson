# {{project-name}}

Run the service from this directory with Rust 1.101 or later.

```sh
cargo run
```

When you see `HTTP listening`, ask for a report for account 7 in another
terminal. The server returns 202 and a job ID. Use it to check progress.

```sh
url=http://127.0.0.1:8080
id=$(curl -fsS -X POST "$url/reports/7")
curl -fsS "$url/jobs/$id"
```

Expect `pending` for five seconds. The handler simulates a temporary
failure, so you may see `retrying`. Run the last command again after the
server logs `report built` to see `succeeded`.

Press Ctrl+C once to stop the server and worker. Restart with the same
`journal.dir` in `kelson.toml` to finish queued work. Change `listen.http`
and the URL together if the port is busy. Any local program can call the API.

Before adding real jobs, stop the app and delete the trial `state` directory.
Replace the sample command and handler in `src/jobs.rs` and remove the
simulated failure. Register the handler in `prepare` in `src/server.rs`.
In `src/routes.rs`, use `send` instead of `send_after` to start jobs immediately.
Update the tests in `src/jobs/tests.rs` and `src/routes/tests.rs` to match.

## Kelson guides

- [Background jobs](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/jobs.md)
- [Listeners and shutdown](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/app.md)
- [Translation and request limits](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/http/service.md)
- [Metrics](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/telemetry.md)
