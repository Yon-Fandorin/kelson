# Create a local app

[All guides](../README.md)

## Generate the project

Use Rust 1.101 or later in both terminals. With rustup you can use
`cargo +1.101.0` in place of `cargo`. Install cargo-generate once with
`cargo install cargo-generate --locked`.

```sh
cargo generate --git https://github.com/Yon-Fandorin/kelson --tag v0.1.0 templates/local-app --name desk-demo
cd desk-demo
cargo run
```

Run the app from its root so Kelson can read `kelson.toml`. The required
`[listen]` section sets `port = 0`, letting the OS choose a free port on
`127.0.0.1`. The default log shows the address and a command after `ready`.

## Call the app and change its settings

Open another terminal in `desk-demo` and run the command from the log.
For example, if the server chose port 49152, run the following command.

```sh
cargo run --example client -- 49152
```

The client prints `desk-demo` and exits. Stop the server with
Ctrl+C. For a fixed port and a different reply, replace `kelson.toml` with
the following settings.

```toml
[listen]
port = 7878

[app]
name = "workbench"
```

Restart with `cargo run`. Now `cargo run --example client -- 7878` prints
`workbench`. If the port is busy, set it back to `0` and use the
new command after restarting. Check [environment overrides](../service/config.md)
if the file changes have no effect.

The template registers its own `listen` section for WebSocket traffic.
To switch to [`App::http`](../http/service.md), add `kelson.features = ["http"]`
under `[dependencies]` in `Cargo.toml`. Remove the WebSocket registration and
replace `listen.port` with the HTTP service's `listen.http` address.
If only `examples/client.rs` still uses `kelson-jsonrpc`, move all three
`kelson-jsonrpc` lines to `[dev-dependencies]`.

## Add a method

In [methods.rs](../../../templates/local-app/src/methods.rs), add a variant to
`Request` and answer it in `handle`. If its result has another type, return an
enum of the results with `#[serde(crate = "kelson_jsonrpc::serde", untagged)]`
from `handle`. The example uses plain JSON-RPC.
Send one text message such as `{"jsonrpc":"2.0","id":1,"method":"status"}`
to the logged WebSocket address. Omit `params` for `status`. The peer replies
to requests and sends nothing for notifications.

The server accepts web pages from `http://127.0.0.1:5173` only. If your
page runs elsewhere, update `ORIGIN` in `src/server.rs`. Programs that are
not browsers, such as the example client, send no Origin and are accepted.
Any local process can connect, so add authentication before exposing private
data or operations. See [local access](../auth/local.md).

The client opens a socket with `kelson_jsonrpc::websocket::connect`.
The server accepts it with `WebSocket::accept`. Both pass their socket to
`Connection::from_websocket`. The template enables only the `websocket`
feature of `kelson-jsonrpc`.

The server handles one connection at a time. It allows five seconds for
the handshake and 30 seconds per session. The example client allows five
seconds for the whole call. If another connection holds the server, close
it and retry `status`. Shutdown can interrupt a reply. The peers disconnect
without a WebSocket close handshake.

The app stores no events. For other transports, see [JSON-RPC](../rpc/json-rpc.md).
