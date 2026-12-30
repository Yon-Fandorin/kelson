# kelson-jsonrpc

Exchange JSON-RPC 2.0 messages over byte streams and WebSockets. Use it to write
a JSON-RPC server or make concurrent calls to another peer. `Connection` matches
replies to calls in either direction.

Add these dependencies to `Cargo.toml`. You need Rust 1.101 or later.

```toml
[dependencies]
kelson-jsonrpc = "0.1"
serde = { version = "1", features = ["derive"] }
```

```rust
use kelson_jsonrpc::{CodecError, Message, RawJson, decode, encode};
use serde::Deserialize;

// The requests that this peer answers, by method name.
#[derive(Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
enum Call {
    Add { a: i32, b: i32 },
}

fn main() -> Result<(), CodecError> {
    let input = br#"{"jsonrpc":"2.0","id":"a","method":"add","params":{"a":1,"b":2}}"#;
    let message = decode(input)?;
    let Message::Request { id, .. } = &message else {
        return Err(CodecError::InvalidMessage);
    };
    let Some(Call::Add { a, b }) = message.parse()? else {
        return Err(CodecError::InvalidMessage);
    };

    let result = RawJson::new(&(a + b))?;
    let reply = encode(&Message::Success { id: id.clone(), result })?;
    assert_eq!(reply, r#"{"jsonrpc":"2.0","id":"a","result":3}"#);

    Ok(())
}
```

Params and results stay JSON text until you name a type for them. Use your own
type or `serde_json::Value` where the shape is open.

To read an ID from a JSON value that you kept, use `Id::try_from` with a `Value`
or `&Value`. It accepts strings, null and integers from `i64::MIN` through
`u64::MAX`, excluding `-0`.

`decode` and `encode` handle one message with no framing. Over a byte stream,
`NdjsonReader` and `NdjsonWriter` carry one message per line, and `ipc::stdio()`
connects a child process to its parent.

## Report a failure

Use `ProtocolError::MethodNotFound.into()` for an unknown method. For application
errors, `JsonRpcError::render(&renderer, &error, &context)` uses the public message
and error code from `kelson_jsonrpc::error`. If you already have a `Rendered` value,
call `JsonRpcError::from_rendered(&renderer, &rendered)`.

For a failed call, `RemoteError::peer_kind` reports the peer's classification.
Import `kelson_jsonrpc::error::CodedError` to use `kind()` for the classification
you report to your own caller. Only use `propagate()` if that caller may see
the peer's entire response.

## Call a peer

Enable the `ipc` feature on `kelson-jsonrpc` and add
`tokio = { version = "1", features = ["macros", "process", "rt", "sync", "time"] }`
to the dependencies above. This example starts `./rpc-server` as a child and
calls it over stdin and stdout.

```rust,no_run
# #[cfg(all(feature = "ipc", not(all(target_arch = "wasm32", target_os = "unknown"))))]
# mod example {
use std::time::Duration;

use kelson_jsonrpc::{Connection, ipc};
use serde::Deserialize;
use tokio::{process::Command, time::timeout};

#[derive(Deserialize)]
struct Status {
    ready: bool,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let child = ipc::spawn(Command::new("./rpc-server"))?;
    let client = Connection::from_child(child)?;

    // `()` sends no params. `serde_json::Value` takes a result of any shape.
    let status: Status = timeout(Duration::from_secs(5), client.call("status", ())).await??;
    println!("{}", status.ready);

    client.shutdown().await?;

    Ok(())
}
# }
# fn main() {}
```

| To reach | Use |
| --- | --- |
| A child process | `ipc::spawn` then `Connection::from_child` |
| A Unix socket (Linux and macOS) | `ipc::connect_uds` then `into_split` and `Connection::from_io` |
| A WebSocket server on Tokio or in a browser | `websocket::connect` then `Connection::from_websocket` |
| An open `kelson_jsonrpc::websocket::WebSocket` | `Connection::from_websocket` |
| Any other newline-delimited stream | `Connection::from_io` |

On Tokio, pass your own streams to `Connection::from_io(reader, writer)?` or an
upgraded socket to `Connection::from_websocket(socket)?`. Both constructors
return an I/O error if there is no current runtime.

To close a WebSocket and wait for the peer's reply, set a deadline around
`client.close_with(1000, "done")`.

## Inspect NDJSON lines

Use `Connection::builder().inspect_lines(...)` with `build_from_child` or
`build_from_io`. Native WebSockets ignore this setting. Browser builds omit
`inspect_lines`. The callback borrows the bytes without LF. It sees malformed
input before the connection ends and outgoing lines before the write, even if
the write fails. It skips oversized lines and a final line without a newline.

```rust,no_run
# #[cfg(all(feature = "ipc", not(all(target_arch = "wasm32", target_os = "unknown"))))]
# mod example {
use kelson_jsonrpc::{Connection, Line, ipc};
use tokio::{process::Command, sync::mpsc::Sender};

fn start(command: Command, sizes: Sender<(&'static str, usize)>) -> std::io::Result<Connection> {
    Connection::builder()
        .inspect_lines(move |line| {
            let size = match line {
                Line::Sent(bytes) => ("sent", bytes.len()),
                Line::Received(bytes) => ("received", bytes.len()),
            };

            let _ = sizes.try_send(size);
        })
        .build_from_child(ipc::spawn(command)?)
}
# }
```

Use `CallStream::id` for the ID of a streaming call. To match arbitrary requests
and replies by `id`, strip a trailing CR and decode the bytes
with `MessageLimit::decode`, or `decode_lenient` if the connection allows a missing
`jsonrpc`. Use the connection's message limit. Redact secrets before recording any
content. Hand slow work to another task. A panic in the callback ends the
connection and kills the child without its exit timeout.

## Wait for room on NDJSON connections

`Connection::builder().wait_when_full()` pauses reads when a request, notification,
subscription event or call stream item hits a [queue or memory limit](#connection-limits).
Use it with `build_from_child` or `build_from_io`.
Native WebSockets ignore this setting. Browser builds omit `wait_when_full`.

Keep draining every queue alongside calls. A pause blocks later replies even
before you start receiving, so waiting only for `call` can deadlock.
If the peer keeps writing without reading replies, run `respond`, `notify` and
`ack` alongside `recv` too, and do not use `serve`. Set deadlines for `initialize`, `resume` and `subscribe`.
They can stall if the peer sends more than you can queue before setup finishes.
If a write fails, any NDJSON connection discards output it has not read yet.

## In a browser

Enable `websocket` and build for `wasm32-unknown-unknown`. Open a socket with
`kelson_jsonrpc::websocket::connect(url).await?` and pass it to
`Connection::from_websocket(socket)?`. The connection starts its own driver
on the browser event loop. The `io` and `ipc` APIs are native only.

- Start receiving alongside the first send to detect gaps in notifications.
- A queue holds up to 1,024 messages for the driver within 64 MiB or the
  message limit, whichever is larger. Overflow ends the connection with
  `ConnectionError::Overflow`.
- The browser hides the reason for a failed upgrade. Use `wss://` for remote
  servers and set deadlines with a timer of your own. To reconnect, open
  another socket and pass it to a new connection.

## Messages before a reply

`call_stream` sends a request and gives what the peer sends before its reply,
one message at a time, and then the reply.

```rust,no_run
# #[cfg(all(feature = "io", not(all(target_arch = "wasm32", target_os = "unknown"))))]
# mod example {
use std::error::Error;

use kelson_jsonrpc::{
    Connection, Incoming, ProtocolError,
    serde_json::{Value, json},
};

async fn prompt(client: &Connection) -> Result<Value, Box<dyn Error>> {
    let params = json!({"text": "Hello"});
    let mut stream = client.call_stream("session/prompt", params).await?;
    while let Some(message) = stream.recv().await? {
        if let Incoming::Request { id, .. } = message {
            let unknown = ProtocolError::MethodNotFound.into();
            client.respond(id, Err::<(), _>(unknown)).await?;
        }
    }

    Ok(stream.reply()?)
}
# }
```

On both `Connection` and `CallStream`, `recv` and `try_recv` deliver only
`Incoming::Request` and `Incoming::Notification`. The handler you pass to
`Connection::serve` gets the same type. Use `Incoming::parse` to read either
as your own enum. To test the handler, build a request with `Message::request`
and convert it with `Incoming::try_from`.

Use `try_recv` to receive without waiting.
`TryRecvError::Empty` means you cannot take a message right now. On a stream,
`Ok(None)` means the peer has replied. Read the result with `reply`.

What the stream holds depends on the peer:

- A kelson server, after `Connection::initialize`: the progress of that call, as
  `kelson/progress` notifications with the `item`. Dropping the stream before
  the reply asks the server to cancel the call, if queue space permits.
- With any other JSON-RPC peer, the stream gets every request and notification
  that the connection reads from the time it starts sending the request until the
  reply. What it read before stays with `recv` and `serve`. You can open one such stream at a time
  and still use `call` on the same connection. If the peer accepts a
  cancellation notification, send it with `stream.id()` and read the stream
  to the end. Dropping the stream only stops waiting.

## Events

Only call `initialize` with a peer that supports kelson extensions. Subscribe to the topics you want to follow. Acknowledge each event after
processing it. The peer may wait for that acknowledgement before sending
the next event.

```rust,no_run
# #[cfg(all(feature = "io", not(all(target_arch = "wasm32", target_os = "unknown"))))]
# mod example {
use std::error::Error;

use kelson_jsonrpc::{Connection, extension};

async fn follow(client: &mut Connection) -> Result<(), Box<dyn Error>> {
    client.initialize(extension::initialize()).await?;
    let mut orders = client.subscribe(&["orders"], None).await?;
    loop {
        let event = orders.recv().await?;
        println!("{event}"); // Process the event here.
        // The event holds its sequence number as a string.
        let seq = event["sequence"].as_str().ok_or("missing sequence")?.parse()?;
        orders.ack(seq).await?;
    }
}
# }
```

## Connection limits

- On Tokio, `websocket::connect` refuses a `ws://` URL that resolves to a
  non-loopback address unless you set `websocket::Connector::allow_plaintext`.
  For `wss://` with the operating system's certificate checks, enable the `tls`
  feature of `kelson-websocket`.
- For a private CA or a client certificate, enable the `rustls` feature of
  `kelson-websocket` and pass your settings to `websocket::Connector::tls_config`.
- For a proxy, open and encrypt the stream yourself, upgrade it with
  `websocket::Connector::connect_stream` and pass the socket to
  `Connection::from_websocket`.
- Calls have no built-in timeout and connections never reopen automatically. After
  a timeout or disconnect, the peer may still have run the request.
  `ConnectionError::is_transient` tells whether connecting again may help. It says
  nothing about sending a call again. Use `client.on_disconnect().await` to
  get the first error and any WebSocket close code from the peer without
  taking messages from `recv`.
- A connection can be lost without notice, and then `recv` waits forever. To
  detect that on Tokio, set `websocket::Connector::keep_alive_timeout`. It is off by
  default, and a limit of 30 seconds pings after 15 seconds of silence and ends
  the connection after 30. Make it longer than the server's slowest request if
  the server reads nothing meanwhile, and longer than your largest message needs
  on your slowest link, since bytes that the operating system or the network
  holds are not counted. NDJSON connections have no such setting.
- To continue a subscription, open a new connection and call `resume`. Give
  each running client its own session if the peer allows only one connection
  per session.
- A child started by `ipc::spawn` gets 3 seconds to exit once its stdin closes,
  and on Unix 3 more after SIGTERM, so `shutdown` can take 6 seconds.
  `ipc::SpawnOptions::exit_timeout` changes the limit. To stop programs
  started by the child too, use `ipc::SpawnOptions::default().process_group().spawn(command)?`.
  This also applies when you drop the connection without calling `shutdown`.
  If the child exits before the connection stops it, other programs can survive
  on Unix. On Windows the connection closes the job when the child exits, killing
  any programs still in it. The new group does not receive Ctrl+C directly
  from the terminal.
- A command with `Stdio::piped()` for stderr needs a reader. Take the pipe with
  `take_stderr` before the first call and read it until it ends.
- `client.wait_child().await?` gives the direct child's exit status even after
  a failed call. Waiting leaves stdin open. Set a deadline if the child might
  wait for input or block on a full pipe. You can wait again after a timeout.
  `shutdown` stops I/O and returns the same status. Both return `None` for
  other connections.
- Up to 256 calls can wait for a reply, and each inbound queue holds 1024
  messages. `ConnectionBuilder` changes both. Memory bounds the queues too: 64 MiB
  for requests, notifications and events, and another 64 MiB for all call
  streams. A request, a notification or a progress item counts as its JSON
  text, and an event as an estimate of its parsed value. An empty queue takes
  one message whatever its size.
- If the peer sends requests or notifications, run `recv` or `serve` alongside
  your calls, and keep reading any subscription you open. By default, a request
  that finds no room gets error code 8. Dropping a call stream sends error code 1
  for unread requests. If either reply with the original ID exceeds the message
  limit, the request goes unanswered and the connection stays open.
  A receiver or a subscription that falls behind loses the connection with
  `ConnectionError::Overflow`. A call stream that you read too slowly keeps the
  connection open, but it can fail its own call and other streams with
  `ConnectionError::StreamOverflow`, because they share their memory.
  Notifications that find no room before the first `recv`, `try_recv` or `serve` are
  dropped, and you cannot tell later. From that call on, keep receiving.
  On NDJSON connections you can [wait for room](#wait-for-room-on-ndjson-connections).

## Accept WebSockets

Enable `websocket` on `kelson-jsonrpc`. Pass the accepted socket to
`Connection::from_websocket` to start the driver. The socket supplies the message
limit and keep-alive setting. To accept a missing `jsonrpc` field, use
`Connection::builder().allow_missing_jsonrpc().build_from_websocket(socket)?`.

- On an axum route, enable `axum` on `kelson-websocket` and use its
  `WebSocketUpgrade` to receive a `WebSocket<Upgraded>`.
  Authenticate the caller and check `allows_origin` before calling `on_upgrade`.
  The callback runs in a separate Tokio task, so track connections yourself
  if shutdown must wait for them.
- On a dedicated port, pass the stream and allowed origins to `WebSocket::accept`.
- For connection admission and graceful shutdown, use `kelson-http` and its
  `websocket::Upgrade` extractor.
- For binary messages or direct access to control frames, use axum's `ws` feature.

## Transport limits

- Batch requests (JSON arrays) are not supported.
- A message can be up to 4 MiB unless you set another `MessageLimit`. Peers do
  not negotiate it, so give both the same value.
- On Tokio, use `keep_alive_timeout` to ping a silent WebSocket peer.
  Browser WebSockets and NDJSON connections have no such setting.
- Set `tungstenite` to `INFO` or `WARN` because `DEBUG` can log close reasons
  and `TRACE` can log upgrade headers and message contents.
- Unix sockets work on Linux and macOS only, and the peer must run as the same
  user.
- `WebSocket::accept` checks the Origin header, which only constrains browsers,
  and accepts clients that send none. Authenticate peers yourself and supply TLS
  where you need it.

## Features

| Feature | Adds |
| --- | --- |
| `io` (default) | Concurrent calls over native NDJSON streams |
| `ipc` | `io` plus child processes, stdio and, on Linux and macOS, Unix sockets |
| `websocket` | `kelson_websocket` as `websocket` and connections over open WebSockets on Tokio and in browsers |

With `default-features = false`, the crate keeps the messages and codec and
builds for `wasm32-unknown-unknown`, so a browser client can share them.

## Documentation

- [API documentation](https://docs.rs/kelson-jsonrpc)
- [Reconnect example](https://github.com/Yon-Fandorin/kelson/blob/main/crates/jsonrpc/examples/reconnect.rs)
- [JSON-RPC connections guide](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/rpc/json-rpc.md)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
