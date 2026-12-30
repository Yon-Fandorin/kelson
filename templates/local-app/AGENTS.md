# Working on {{project-name}}

- Keep startup and exit handling in `src/main.rs` and the listener in
  `src/server.rs`. Register settings with `App` and put local defaults in
  `kelson.toml`.
- Add JSON-RPC methods in `src/methods.rs` as the README describes. Keep the
  listener on loopback and check the page Origin before serving calls.
- Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and
  `cargo test`. The test checks registered error codes.
- Follow the README to exercise the server with `examples/client.rs`.
  Check the reply after a restart whenever you change the settings.
