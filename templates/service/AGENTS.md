# Working on {{project-name}}

- Keep startup and exit handling in `src/main.rs` and local settings in
  `kelson.toml`.
- Define jobs in `src/jobs.rs` and register them in `prepare` in `src/server.rs`.
  A crash can cause a job to run again. Keep external effects idempotent.
- Add HTTP routes and handlers in `src/routes.rs`.
- Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and
  `cargo test`. Use the fake clock in `src/jobs/tests.rs` to test retries.
- Follow the README to check a job by ID across a restart.
