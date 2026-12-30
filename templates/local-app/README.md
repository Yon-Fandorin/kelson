# {{project-name}}

Run the server from this directory with Rust 1.101 or later.

```sh
cargo run
```

When you see `ready`, copy the `cargo run --example client -- ...` command
from the log into a second terminal in this directory. The client calls
`status` over WebSocket and prints `{{project-name}}`.

Press Ctrl+C in the server terminal. To change the reply, add the following
section to `kelson.toml`, restart the server and use the new command.

```toml
[app]
name = "workbench"
```

The client now prints `workbench`. To keep the same port across
restarts, change `listen.port` from `0` to a free port such as `7878`.

The app enables `kelson-jsonrpc` with the `websocket` feature. The client
opens a socket with `websocket::connect` and the server accepts it with
`WebSocket::accept`. Each starts JSON-RPC with `Connection::from_websocket`.

The server accepts one local connection at a time. It allows 5 seconds
for the WebSocket handshake and up to 30 seconds for the session.
The only allowed page origin is `http://127.0.0.1:5173`. To serve a page
from another origin, change `ORIGIN` in `src/server.rs`. The server also
accepts local programs that send no Origin, such as the example client.
Authenticate callers before adding sensitive operations.

Define each new method as a variant of `Request` in `src/methods.rs` and
answer it in `handle`. If its result has another type, return an enum of the
results with `#[serde(crate = "kelson_jsonrpc::serde", untagged)]` from `handle`.
