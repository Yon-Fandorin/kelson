# JSON-RPC connections

[All guides](../README.md)

If you don't need JSON-RPC, use [`kelson-websocket`](../../../crates/websocket/README.md)
for text or JSON messages and [`kelson-ipc`](../../../crates/ipc/README.md) for
byte streams over child process pipes or Unix sockets.

## Exchange JSON-RPC messages

With Rust 1.101 or later, run `cargo new --bin rpc-demo`. Add these lines
under `[dependencies]` in `rpc-demo/Cargo.toml`.

```toml
kelson-jsonrpc = "0.1"
serde = { version = "1", features = ["derive"] }
```

Replace `rpc-demo/src/main.rs` with this example. It reads a request and echoes
its ID in the reply.

```rust
use kelson_jsonrpc::{CodecError, Message, RawJson, decode, encode};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input = br#"{"jsonrpc":"2.0","id":"a","method":"ping"}"#;
    let Message::Request { id, .. } = decode(input)? else {
        return Err(CodecError::InvalidMessage.into());
    };

    let reply = Message::Success { id, result: RawJson::new("pong")? };
    println!("{}", encode(&reply)?);

    Ok(())
}
```

Run `cargo run` in `rpc-demo`. It prints `{"jsonrpc":"2.0","id":"a","result":"pong"}`.
To try an error response, copy the [first crate example](https://docs.rs/kelson-jsonrpc)
into `rpc-demo/src/main.rs` and run it again. It checks the round trip for
a missing method and exits silently on success.

Either peer can send a request without a handshake. An omitted ID means a
notification, which must never receive a reply. An explicit null ID still
identifies a request when a method is present. Use strings or integers from
`i64::MIN` through `u64::MAX` for new calls. Write zero as `0`, since the
codec rejects `-0`.

Supply one complete JSON object at a time, up to 4 MiB in either direction
by default. The standalone codec rejects batch arrays. Use the
[newline-delimited JSON (NDJSON) reader and writer](#stream-json-rpc-messages)
for byte streams.
After a decode error, discard that message and resume at the next boundary.
A decoded `Message::Failure` carries the peer's error.

For an application failure, build a `JsonRpcError` with
`JsonRpcError::render(&renderer, &error, &context)`. Import `Renderer`, `Error` and
`RenderContext` from `kelson_jsonrpc::error`. If you already rendered the error,
call `JsonRpcError::from_rendered(&renderer, &rendered)`. The error uses the kind's
gRPC number and the translated public message. By default, `data` contains the
application code, any field violations and any retry delay rounded up to milliseconds.
Use `Renderer::include` to add optional fields. A custom `Renderer::with_body`
function supplies all of `data`, even if it returns JSON null.

JSON-RPC requires `"jsonrpc":"2.0"` in every message, so a message without it is
refused. For a peer that leaves it out, call `allow_missing_jsonrpc` on an
`NdjsonReader` or `Connection::builder()`. For an open socket, use
`Connection::builder().allow_missing_jsonrpc().build_from_websocket(socket)?`.
With the standalone codec, use `MessageLimit::decode_lenient`. These options
still reject any other version. Outgoing messages always carry the member.

To allow larger or smaller messages, create a `kelson_jsonrpc::MessageLimit` with
the size in bytes and use its `decode` and `encode`. One limit covers both
directions of a connection. Give both peers the same value. `MessageLimit::new`
accepts byte counts from 1 through `isize::MAX as usize - 128 * 1024`, inclusive.
WebSocket settings take a byte count. Pass `limit.get()`. A socket with a
zero limit can carry empty text, but handing it to `Connection` returns
`io::ErrorKind::InvalidInput`.

| Where | Setting |
|---|---|
| NDJSON streams | `NdjsonReader::max_message_size` and `NdjsonWriter::max_message_size` |
| NDJSON connection | `Connection::builder().max_message_size(limit)` then `build_from_io` or `build_from_child` |
| Dedicated WebSocket | `WebSocket::accept_with_limit` or `Connector::max_message_size` before `connect` or `connect_stream` |
| WebSocket on an axum route | `WebSocketUpgrade::max_message_size` |
| WebSocket managed by `kelson-http` | `websocket::Upgrade::max_message_size` |

`Connection::from_websocket` and `build_from_websocket` keep the socket's limit.
For stdio, configure the child's NDJSON reader and writer separately from the parent's
`ConnectionBuilder`. An oversized incoming message ends a
`kelson_jsonrpc::Connection` with `ConnectionError::MessageTooLarge` on every
transport. A standalone `NdjsonReader` can recover at the next line.

Each connection buffers a whole message before decoding it, so a raised limit
raises the memory one connection can hold.

To share the messages and the codec with a browser client built for
`wasm32-unknown-unknown`, depend on `kelson-jsonrpc` with `default-features = false`
and no other features. This drops the default `io` feature and its Tokio
transports and keeps `Message`,
`encode`, `decode`, the error types and `kelson_jsonrpc::extension`.

## Use your own types

Name your own types for what you send and receive. `decode` checks the params
and result of a message but leaves them as JSON text, [`RawJson`](../../../crates/jsonrpc/src/raw_json.rs),
until you name a type. Where the shape is open, name `serde_json::Value`
instead.

Write the notifications and requests of a connection as one enum with
`#[serde(tag = "method", content = "params")]`. The variant names are the method
names, so match a peer's spelling with `rename_all` or `rename`. This example
uses the `serde` dependency in `rpc-demo`.

```rust
use kelson_jsonrpc::{CodecError, Message, decode, encode};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
enum Event {
    Changed { name: String },
    Closed,
}

fn main() -> Result<(), CodecError> {
    let message = Message::notification(&Event::Changed { name: "a".into() })?;
    let text = encode(&message)?;

    match decode(text.as_bytes())?.parse()? {
        Some(Event::Changed { name }) => println!("{name} changed"),
        Some(Event::Closed) => println!("closed"),
        // A method name that this peer does not know.
        None => {},
    }

    Ok(())
}
```

`Message::parse` and `Incoming::parse` read requests and notifications the same way.

- A method name that the enum does not have gives `None`, so a peer can add
  methods. Do not add a `#[serde(other)]` variant for this; it refuses an unknown
  name that has params.
- A name that it has, with params that do not match, is an error. The error does
  not quote the content.
- A variant without content or with only optional fields accepts both omitted
  params and `"params": {}`. A variant whose content is an `Option<T>` reads
  `{}` as `None` when `T` requires a field.
- A borrowed `&str` cannot represent a JSON string with escapes such as `\n`.
  Use `String` or `#[serde(borrow)]` with `Cow<'a, str>` for text the peer chooses.

The codec and `NdjsonReader::recv` give you a `Message`. To reuse a
`Connection::serve` handler, pass it the request or notification from
`Incoming::try_from(message)`. For a response, the conversion returns the
original message in `Err` and `Message::parse` returns `None`. Read a successful
result with `RawJson::parse`.

`Message::request(id, &call)` builds a request. To put the same large value into
several messages, serialize it once with `RawJson::new` and put the `RawJson`
where the value would go, in a `Message` or in a field of your own type.

A derived struct refuses params that repeat one of its keys, while
`serde_json::Value` keeps the last one.

## Stream JSON-RPC messages

To match replies to concurrent calls, use
`let peer = kelson_jsonrpc::Connection::from_io(reader, writer)?;`. On native targets the constructors
`from_io`, `from_child` and `from_websocket` start a task on the current Tokio runtime.
They and their corresponding builder methods return an I/O error outside a runtime.

Use `kelson_jsonrpc::NdjsonReader` and `NdjsonWriter` with Tokio byte streams.
Each send writes one JSON object, adds a line feed (LF) and flushes.
The reader also accepts a carriage return followed by a line feed (CRLF).
Both directions allow 4 MiB of JSON per line unless you set another
`MessageLimit`.

To try both directions in memory, run `cargo new --bin rpc-pair`. Add these
lines under `[dependencies]` in `rpc-pair/Cargo.toml`.

```toml
kelson-jsonrpc = "0.1"
tokio = { version = "1", features = ["io-util", "macros", "rt"] }
```

Replace `rpc-pair/src/main.rs` with this example. It uses a separate pipe for
each direction so that the client can close its output before the server
replies. Each pipe holds just one byte, so each sender runs alongside the
peer reading its message.

```rust
use kelson_jsonrpc::{CodecError, FrameError, Id, Message, NdjsonReader, NdjsonWriter, RawJson};
use tokio::io::duplex;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), FrameError> {
    let (client_out, server_in) = duplex(1);
    let (server_out, client_in) = duplex(1);
    let mut client_writer = NdjsonWriter::new(client_out);
    let mut server_reader = NdjsonReader::new(server_in);
    let mut server_writer = NdjsonWriter::new(server_out);
    let mut client_reader = NdjsonReader::new(client_in);

    let call = Message::Request {
        id: Id::Number(1.into()),
        method: "ping".into(),
        params: None,
    };
    let (sent, received) = tokio::join!(client_writer.send(&call), server_reader.recv());
    sent?;
    let Some(Message::Request { id, .. }) = received? else {
        return Err(CodecError::InvalidMessage.into());
    };

    assert_eq!(id, Id::Number(1.into()));
    drop(client_writer);
    assert_eq!(server_reader.recv().await?, None);

    let reply = Message::Success { id, result: RawJson::new("pong")? };
    let (sent, received) = tokio::join!(server_writer.send(&reply), client_reader.recv());
    sent?;
    assert_eq!(received?, Some(reply));
    println!("reply received");

    Ok(())
}
```

Run `cargo run` in `rpc-pair`. It prints `reply received` after checking the
response and its ID. Dropping a writer lets the opposite reader drain the
pipe to EOF. The other direction stays open.

Keep the reader across calls. If you cancel `recv`, the next call resumes the
partial line. An oversized line fails as soon as the reader detects the
excess. The next call skips the rest of that line. An empty line or an
unterminated final line is an error.

Use `NdjsonReader::inspect_lines` or `NdjsonWriter::inspect_lines` to see the
bytes without LF. The reader keeps CR and shows even empty or malformed lines
before decoding. It skips oversized and unterminated lines. The writer shows
each line that passes validation before trying to write it. To see both
directions, use [`ConnectionBuilder::inspect_lines`](../../../crates/jsonrpc/README.md#inspect-ndjson-lines).
Redact secrets before logging and keep the callback short.

If `send` rejects a message before I/O, correct it and send again. After
cancellation during I/O or an I/O error, discard the connection. The peer
might already have received the message.

`Connection` validates and encodes each message once before it enters the queue.
If you handle the transport yourself, pass a message to `NdjsonWriter::send`,
or use `limit.encode(&message)?` to get a `String` for `socket.send_text`.

## Accept JSON-RPC connections

To run a child process that echoes the requested method, create a binary
with `cargo new --bin rpc-child`. Add these lines under `[dependencies]` in
`rpc-child/Cargo.toml`.

```toml
kelson-jsonrpc = { version = "0.1", features = ["ipc"] }
tokio = { version = "1", features = ["macros", "rt"] }
```

Replace `rpc-child/src/main.rs` with the following code.

```rust
use kelson_jsonrpc::{FrameError, Message, NdjsonReader, NdjsonWriter, RawJson, ipc};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), FrameError> {
    let (input, output) = ipc::stdio();
    let mut reader = NdjsonReader::new(input);
    let mut writer = NdjsonWriter::new(output);
    while let Some(message) = reader.recv().await? {
        if let Message::Request { id, method, .. } = message {
            let reply = Message::Success { id, result: RawJson::new(&method)? };
            writer.send(&reply).await?;
        }
    }

    Ok(())
}
```

Run this command in `rpc-child` from a POSIX shell with rustup.

```sh
echo '{"jsonrpc":"2.0","method":"hello","id":7}' | cargo +1.101.0 run --quiet
```

It prints `{"jsonrpc":"2.0","id":7,"result":"hello"}`. The child skips
notifications and exits on EOF or the first error. Keep logs on stderr.
Close the pipe feeding the child's stdin so a pending read can finish.

For a server, add `net` to the Tokio features and pick a transport.

- On Linux and macOS, [`ipc::UdsListener::bind`](../../../crates/ipc/src/uds/listener.rs)
  takes an absolute socket path in a private directory you control (mode 0700). It creates a
  socket with mode 0600. Call `accept` to check the peer's user ID and get
  a Unix stream. Pass the halves from `into_split` to `Connection::from_io`.
  Call `close` to check for cleanup errors.
- On an existing axum server, enable `axum` on `kelson-websocket` and extract
  [`WebSocketUpgrade`](../../../crates/websocket/src/native/axum/upgrade.rs)
  in a GET handler. It accepts HTTP/1.1 only and refuses a URL with a query
  (403). Authenticate the caller and check `kelson_websocket::allows_origin`
  before calling `on_upgrade`. The callback receives a `WebSocket<Upgraded>`
  in a separate Tokio task. To make calls, enable `websocket`
  on `kelson-jsonrpc` and use
  `let peer = Connection::from_websocket(socket)?;` inside that task.
  Decide which connections to admit and track them if shutdown must wait for them.
  `axum::serve` leaves `TCP_NODELAY` off, so set it with `ListenerExt::tap_io`.
  The next item explains why, and how `keep_alive_timeout` drops a client that
  vanished.
- On a dedicated WebSocket port, enable the `websocket` feature on
  `kelson-jsonrpc`. The server example also uses Tokio's `time` feature for
  deadlines.
  [`WebSocket::accept`](../../../crates/websocket/src/native/socket.rs) takes a dedicated
  stream and a list of page origins, each a `kelson_jsonrpc::websocket::Origin` parsed from
  text such as `https://app.example.org`. It rejects duplicate or unlisted
  origins and URLs with a query. A request without an Origin header does not
  come from a web page and is accepted. Use one JSON object per text message,
  up to 4 MiB, or use `accept_with_limit` for another limit. Other clients can
  send any Origin or none. Authenticate them before granting access and set
  timeouts for the handshake and I/O. Use `Connection::from_websocket` for RPC,
  or exchange text with `recv_text` and `send_text` and
  [close the connection](#close-a-websocket) when done. If both peers may send
  large messages at the same time,
  [split the socket](#send-and-receive-at-the-same-time) at both ends. Set
  `TCP_NODELAY` on the accepted stream, or a small message can wait tens of
  milliseconds until the client acknowledges the one before it. To give up on a
  client that vanished without closing the connection, call `keep_alive_timeout`
  on the socket. It pings the client after half of the limit and ends the
  connection when no byte moves for all of it. Allow enough time for the
  slowest request, since the peer answers pings only while it reads. Also allow
  for your largest message on your slowest link, because bytes that the operating
  system or the network holds are not counted. A Linux socket can hold a few MiB
  of them, and `TCP_NOTSENT_LOWAT` on the accepted stream limits what waits
  unsent.
- For connection admission and graceful shutdown, enable the
  `websocket` feature on `kelson-http`. Extract
  [`kelson_http::websocket::Upgrade`](../../../crates/http/src/websocket/upgrade.rs) in a route of a
  router wrapped by `Http`, authenticate the caller and check the Origin before
  calling `on_upgrade`. `Http::local_only` checks non-`null` origins against Host.
  If every supplied Origin must match your list, use
  [`kelson_http::websocket::allows_origin`](../../../crates/auth/README.md#kelson-auth).
  Like `WebSocketUpgrade`, the extractor accepts only HTTP/1.1 GET and rejects
  a URL with a query (403). The callback receives a `WebSocket<Upgraded>` from
  `kelson_http::websocket` and a lifecycle handle. To detect silent clients,
  [enable pings](#ping-the-clients-of-upgrade) on the socket.
  To handle [typed messages](#use-your-own-types), decode each text message
  with `limit.decode(text.as_bytes())?` and send replies with
  `socket.send_text(limit.encode(&reply)?).await?`. For calls in both
  directions, pass the socket to `Connection::from_websocket`.
  `Upgrade::max_message_size` sets the limit in bytes for both directions
  (4 MiB by default).

  The server admits the connection just before sending 101. Upgrades still
  succeed during the shutdown delay. Once admission closes, the server answers
  503 with `Retry-After`. When `Handle::closed` resolves, send the last replies
  and [close the socket](#close-a-websocket) with
  `socket.close_with(1001, "server shutting down")`.
  If you passed the socket to a `Connection`, call
  `client.close_with(1001, "server shutting down")` instead.
  Set the reply timeout shorter than the drain timeout.
  Shutdown waits for the callback to return, so await the connection's work
  inside it. At the deadline the lifecycle requests cancellation and the
  callback is dropped on its next poll.
- For binary messages or direct access to control frames, enable
  axum's `ws` feature in your application and use `axum::extract::WebSocketUpgrade`.

### Send and receive at the same time

On a `kelson_jsonrpc::websocket::WebSocket`, each peer can fill its output buffer while waiting
for the other to read. Configure the socket, then call `split` on each end.
Keep the receiver running even when the sender is idle. It also answers pings
and the peer's close frame. Splitting starts no background task.

For example, to route messages during one send, pin that send **before** the
loop. Creating a new `tx.send_text(text)` inside `select!` on each iteration
would cancel a pending send whenever a message arrives. Cancelling during I/O
closes both halves, and the peer might already have received the message.

```rust
let text = limit.encode(&message)?;
let (mut tx, mut rx) = socket.split();
{
    let mut send = std::pin::pin!(tx.send_text(text));
    loop {
        tokio::select! {
            result = &mut send => {
                result?;
                break;
            }
            incoming = rx.recv_text() => match incoming? {
                Some(text) => route(limit.decode(text.as_bytes())?),
                None => return Ok(()),
            }
        }
    }
}
```

Continue reading with `rx.recv_text()` after the send. If the peer closes during a
send, either `recv_text` can return `None` first or the send can return
`WebSocketError::Closed` first. Both end the connection. Use
`rx.peer_close_code()` to read the status code if the peer sent one.

If a send fails during I/O, `rx.recv_text()` still delivers complete messages
from the WebSocket buffer and at most one immediately available read. It then returns `WebSocketError::Closed`.
A keep-alive timeout discards buffered input.

[The native socket documentation](../../../crates/websocket/src/native/socket.rs)
describes how to split the socket. Closing discards unread messages. Once one
peer has all the replies it needs, it can call `tx.close()` with a deadline.
The other peer keeps reading until it receives the close frame.

### Close a WebSocket

On a `kelson_jsonrpc::websocket::WebSocket` or its sending half, `close()` sends a close
frame without a code. Use `close_with` to tell the peer why you are leaving.
For example, a server about to restart can send code 1001.

```rust
socket.close_with(1001, "restarting").await?;
```

On Tokio, both calls consume the socket or sender, flush pending pongs and wait for the
peer's close frame. Set a deadline. A reason longer than 123 bytes is cut at
the last UTF-8 character boundary that fits. A code that tungstenite disallows,
such as 1005, 1006 or 1015, ends the connection without sending a close frame
and returns `WebSocketError::InvalidCloseCode`.

When `recv_text` detects a protocol violation (1002), invalid UTF-8 (1007) or a
frame or message over the limit (1009), it tries to send that code after any
unfinished output. It returns the original error without waiting for space or
a reply. A blocked write or a TCP reset from unread input can hide the code
from the peer. Network errors, keep-alive timeouts and cancellation do not
trigger a close frame. A binary message or a codec error consumes just that
message, so you can call `recv_text` again on a raw socket.

On a `kelson_jsonrpc::Connection`, pass the code as a `u16`. For example, on Tokio
you can give a native WebSocket five seconds to close.

```rust
use std::time::Duration;
use tokio::time::timeout;

timeout(Duration::from_secs(5), client.close_with(1001, "restarting")).await??;
```

`Connection::close_with` consumes the connection. Calls waiting for replies end as
with `shutdown`. The driver finishes the message it is writing, discards
queued writes and wakes their senders. It then sends the close frame and
waits for the peer's close frame. The same 123-byte limit applies.

The native driver stops reading while it writes the close frame, so the peer
must keep reading even while sending. If the driver has already read the
peer's close frame, it finishes the reply and reports `ConnectionError::Closed`.
If the peer sent its frame first but the driver has yet to read it,
`close_with` can return `Ok(())`. Cancelling `close_with` requests shutdown
and can interrupt a write or the handshake. The peer may already have
received the frame.

A browser accepts only 1000 and 3000 through 4999. Invalid codes return
`ConnectionError::WebSocket(WebSocketError::InvalidCloseCode(code))`.
Other transports return `ConnectionError::Unsupported`. Both errors stop
the connection. In a browser, the driver waits for the close event.

Use `Connection::shutdown` when you can interrupt writes. A native WebSocket
disconnects without a close frame. A browser driver calls `close()` and
returns without waiting for the peer.

### Ping the clients of `Upgrade`

Start the callback with `let mut socket = socket.keep_alive_timeout(limit);`. The
[`rpc_ping` example](../../../crates/http/examples/rpc_ping.rs) sets a five-minute
limit. After half that time without progress the socket sends a ping. After the
full limit it returns `WebSocketError::TimedOut`, so the callback can return
and release its admission. The timer runs while you poll a receive, send or close.
Allow for the client's slowest request, since it answers pings only while it
reads, and for your largest message on the slowest link. Behind a
[reverse proxy](../../../crates/auth/README.md#kelson-auth), raise its idle
limit (such as `proxy_read_timeout` in nginx) or choose a shorter `limit`.
The example checks `Handle::closed` between replies, so a blocked send can
still delay shutdown until the deadline.

## Raw Unix streams

On Linux and macOS, call `listener.accept().await?` on the server and
`kelson_ipc::connect_uds(path).await?` on the client. Both return a
[same-user](../../../crates/auth/README.md#kelson-auth) `tokio::net::UnixStream`
without reading or splitting it. Use `kelson-ipc` directly for your own framing.
For JSON-RPC, enable `ipc` on `kelson-jsonrpc` and use its re-export.

```rust
use kelson_jsonrpc::{Connection, ipc};

async fn open(path: &std::path::Path) -> std::io::Result<Connection> {
    let (reader, writer) = ipc::connect_uds(path).await?.into_split();
    Connection::from_io(reader, writer)
}
```

Use a trusted absolute path on both ends. Only the server checks the
immediate parent directory. Keep that directory and its ancestors stable
and prevent concurrent replacement during binding, connection and cleanup.
Cancelling a pending accept leaves the next connection available. If the
client cancels a connection attempt, the server may already have accepted it.

Keep the listener alive to reserve the name. Closing or dropping it leaves
open streams usable. `close` removes the name if it still identifies the
original socket and succeeds if the name is missing. A change in file type,
device or inode leaves the replacement in place and returns an error.
Dropping the listener attempts the same cleanup and ignores errors.

If `bind` fails because it could not read the path of the socket it just
created, its error says that the socket name may remain. `bind` leaves the
name in place, since it cannot confirm that the name is still its own
socket. Before binding the same path again, keep other processes from
replacing the path. If the path no longer exists, bind again. Remove what
remains only after confirming that it is the unused socket you manage.
Leave a regular file, a symlink or an entry whose owner is unclear in
place.

## Call a JSON-RPC peer

Build [the echo child](#accept-json-rpc-connections) first. In the directory
that contains `rpc-child`, run `cargo new --bin rpc-client`. Add these lines under
`[dependencies]` in `rpc-client/Cargo.toml`.

```toml
kelson-jsonrpc = { version = "0.1", features = ["ipc"] }
serde = { version = "1", features = ["derive"] }
tokio = { version = "1", features = ["io-util", "macros", "process", "rt", "time"] }
```

Replace `rpc-client/src/main.rs` with this code.

```rust
use std::{env, error::Error, time::Duration};

use kelson_jsonrpc::{Connection, ipc};
use tokio::{process::Command, time::timeout};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let program = env::args_os().nth(1).ok_or("missing child path")?;
    let child = ipc::spawn(Command::new(program))?;
    let client = Connection::from_child(child)?;
    // `()` sends no params. The echo child answers with the method name.
    let call = client.call("hello", ());
    let result: String = timeout(Duration::from_secs(5), call).await??;
    println!("{result}");

    client.shutdown().await?;

    Ok(())
}
```

In `rpc-client`, run `cargo +1.101.0 run --quiet -- ../rpc-child/target/debug/rpc-child`.
If Cargo uses another target directory, pass the actual executable path.
The program prints `hello`.

`call` sends params that serialize to an object or an array, such as your own
struct or `serde_json::json!`, and parses the result into the type that you name.
A result of the wrong type gives `ConnectionError::Protocol`. The peer has run
the request by then, and the connection stays open. To drop a result, name
`serde::de::IgnoredAny`. `notify` takes the method name and params as one value,
such as a variant of the [enum above](#use-your-own-types).

The first message is the call itself. Methods under `kelson/` require negotiation.
Use `Connection::subscribe` and `Subscription::unsubscribe` to manage subscriptions.

`Connection` matches replies to outgoing calls. Its `recv` and `try_recv`
methods deliver only `Incoming::Request` and `Incoming::Notification`.
Match `Incoming::Request` to get the ID for `respond`.

To handle one message at a time, run `client.serve(handler)` alongside your calls.
The handler reads each `Incoming` with `Incoming::parse` and returns the result
of a request.

```rust,ignore
client
    .serve(|message| async move {
        match message.parse::<Ask>() {
            Ok(Some(Ask::Confirm { path })) => Ok(path.ends_with(".log")),
            Ok(None) => Err(ProtocolError::MethodNotFound.into()),
            Err(_) => Err(ProtocolError::InvalidParams.into()),
        }
    })
    .await?;
```

`serve` discards what the handler returns for a notification. Cancelling a
call stops waiting for a reply. The peer may still have executed it.
Check the outcome before retrying.

On Linux and macOS, [open a Unix stream](#raw-unix-streams) to check the
server's user ID before making calls.

### Read what arrives before a reply

`call` returns only the reply. [`Connection::call_stream`](../../../crates/jsonrpc/src/connection/handle.rs)
lets you read requests and notifications before the reply. Both `CallStream::recv`
and `CallStream::try_recv` return `Some(Incoming)` for each one.

```rust,ignore
let mut stream = client.call_stream("session/prompt", params).await?;
while let Some(message) = stream.recv().await? {
    // Handle messages in the order they arrived.
}

let reply: Value = stream.reply()?; // The refusal of the peer is an error here.
```

The stream does not borrow the `Connection`, so `respond`, `notify` and `call` work
while you read it. `recv` returns an error when the connection is lost or the
stream falls behind, after the messages that had arrived. `reply` fails with
`ConnectionError::StreamNotEnded` until `recv` or `try_recv` reaches the end.
`try_recv` returns `Err(TryRecvError::Empty)` while you wait and `Ok(None)`
when you can read the reply.

What the stream holds depends on the peer. A JSON-RPC notification does not say
which call it belongs to, but kelson's progress does.

#### A kelson peer

After `initialize`, the stream gets only the progress of its call, as
`kelson/progress` notifications. Name the variant of your enum after that method
and give it the `item`:

```rust,ignore
#[derive(Deserialize)]
#[serde(tag = "method", content = "params")]
enum Update {
    #[serde(rename = "kelson/progress")]
    Progress { item: String },
}

let mut stream = client.call_stream("report.write", ()).await?;
while let Some(message) = stream.recv().await? {
    if let Some(Update::Progress { item }) = message.parse()? {
        println!("{item}");
    }
}

let pages: u32 = stream.reply()?;
```

On the server, send each item with the request ID. Use the same ID for
the final reply.

```rust,ignore
use kelson_jsonrpc::extension;

let item = "Writing page 1";
writer.send(&extension::progress(&id, item)?).await?;
```

Requests and other notifications from the server still go to `recv` and `serve`,
so run one of them alongside if the server asks questions. A connection can
hold several of these streams. Dropping one before the reply asks the server to
cancel the call, if queue space permits.

A stream that you open before `initialize` keeps taking the requests and the
other notifications until its reply.

#### Any other peer

The stream gets every request and notification that the connection reads from the
time it starts sending the request until the reply. What it read before stays
with `recv` and `serve`.
Answer the requests in your loop. This function reads one turn of an agent that
reports with `session/update` and asks with `session/request_permission`:

```rust
use std::error::Error;

use kelson_jsonrpc::{
    Connection, Incoming, ProtocolError,
    serde_json::{Value, json},
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(tag = "method", content = "params")]
enum FromAgent {
    #[serde(rename = "session/update")]
    Update(Value),
    #[serde(rename = "session/request_permission")]
    Permission(Value),
}

async fn prompt(client: &Connection, params: Value) -> Result<Value, Box<dyn Error>> {
    let mut stream = client.call_stream("session/prompt", params).await?;
    while let Some(message) = stream.recv().await? {
        let from_agent = message.parse::<FromAgent>()?;
        if let Some(FromAgent::Update(update)) = &from_agent {
            println!("{update}");
        }

        if let Incoming::Request { id, .. } = &message {
            let reply = match from_agent {
                Some(FromAgent::Permission(request)) => Ok(decide(&request)),
                _ => Err(ProtocolError::MethodNotFound.into()),
            };

            client.respond(id.clone(), reply).await?;
        }
    }

    Ok(stream.reply()?)
}

// Refuses every permission. Ask your user here.
fn decide(_request: &Value) -> Value {
    json!({"outcome": {"outcome": "cancelled"}})
}
```

Mind these limits with such a peer:

- A connection holds one such stream at a time. A second one fails with
  `ConnectionError::AlreadyStreaming`, while `call` works beside it. To follow two
  prompts at once, open two connections.
- The stream also gets the messages that have nothing to do with its call.
- Dropping the stream only stops waiting. The connection answers unread requests with
  error code 1 if the reply fits the message limit. Later messages go to `recv`
  or to the next stream.

JSON-RPC has no standard cancellation message. If the peer accepts
`$/cancelRequest`, use the ID of the original request. Keep reading the
stream and answering requests until the peer replies.

```rust,ignore
client.notify(&json!({
    "method": "$/cancelRequest",
    "params": { "id": stream.id() }
})).await?;
```

#### A stream that falls behind

On NDJSON connections, [`ConnectionBuilder::wait_when_full`](../../../crates/jsonrpc/README.md#wait-for-room-on-ndjson-connections)
pauses reads when any inbound queue runs out of space. Keep draining every
queue alongside calls, since a pause also delays later replies.
Waiting only for `call` can deadlock, even before you start receiving.
If the peer keeps writing without reading replies, run `respond`, `notify` and
`ack` alongside `recv` too, and do not use `serve`.
Native WebSockets ignore this setting. Browser builds omit `wait_when_full`.

Each call stream holds up to 1,024 messages by default. Change the count with
`ConnectionBuilder::receive_buffer_capacity`. The connection's call streams share a
64 MiB budget separate from the one for `recv` and subscriptions. Each empty
queue can take one message even when the budget is exhausted.

By default, a request that finds no room gets error code 8. If this refusal
or the error for an unread request exceeds the message limit with the original
ID, the request goes unanswered and the connection stays open. A notification
or a progress item that finds no room fails its call with
`ConnectionError::StreamOverflow` and leaves the connection open.

A peer other than a kelson server does not learn of this and keeps running the
call. Its next requests and notifications go to `recv` and `serve`, and its late
reply is ignored. Answer its requests there, or it may wait for you forever. If
you open the next stream before the peer is done, that stream also gets what is
left of the old call.

### Connect over WebSocket

Enable `websocket` on `kelson-jsonrpc`. Open a socket with
[`websocket::connect`](../../../crates/websocket/src/native/dial/connector.rs)
and pass it to `Connection::from_websocket`. For native `wss://`, add
`kelson-websocket` with the `tls` feature. For example, a WebSocket-only
client can use these dependencies.

```toml
kelson-jsonrpc = { version = "0.1", default-features = false, features = ["websocket"] }
kelson-websocket = { version = "0.1", features = ["tls"] }
tokio = { version = "1", features = ["macros", "rt", "time"] }
```

To send headers, pass a `ClientRequestBuilder` to the connector. A user name and password
in the URL are not sent, so use an `Authorization` header. This program sends a
token. It takes the URL as its first argument and reads the token from `TOKEN`.

```rust
use std::{env, error::Error, time::Duration};

use kelson_jsonrpc::{
    Connection,
    serde_json::Value,
    websocket::{
        Connector,
        tungstenite::{ClientRequestBuilder, http::Uri},
    },
};
use tokio::time::timeout;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let url: Uri = env::args().nth(1).ok_or("missing URL")?.parse()?;
    let token = env::var("TOKEN")?;
    // `Debug` output of the request shows the token, so do not log it.
    let request =
        ClientRequestBuilder::new(url).with_header("Authorization", format!("Bearer {token}"));

    let limit = Duration::from_secs(30);
    // Ping after 15 seconds of silence and end the connection after 30.
    let connector = Connector::default().keep_alive_timeout(limit);
    let socket = timeout(limit, connector.connect(request)).await??;
    let client = Connection::from_websocket(socket)?;
    let status: Value = timeout(limit, client.call("status", ())).await??;
    println!("{status}");

    client.shutdown().await?;

    Ok(())
}
```

A network can drop a connection without telling either side, for example when a
laptop sleeps or a NAT entry expires. `keep_alive_timeout` is off by default, and
without it `recv` and calls wait forever on such a connection. When the timer
expires, waiting calls, subscriptions and `recv` fail with an `Unavailable` error.
After a long pause, the driver may send one more ping and wait a little longer
for a reply.

- A server answers a ping only while it reads. One that handles a request before
  it reads the next looks silent meanwhile, so make the limit longer than its
  slowest request.
- Bytes that the operating system or the network holds leave without being
  counted, and a ping waits behind them, so also make the limit longer than your
  largest message needs on your slowest link. On Linux and Android, `websocket::connect`
  tries to set `TCP_NOTSENT_LOWAT` to 128 KiB so that little output waits
  unsent, and continues if that fails.
- A socket that you pass to `Connection::from_websocket` keeps its own setting.
  NDJSON connections have no keep-alive timer.

A `ws://` connection is not encrypted, so `websocket::connect` refuses a host that is not
this machine with `WebSocketError::PlaintextNotAllowed`. Inside a private or
encrypted network you can allow it. Anyone on the path can then read and change
the headers and messages, tokens included.

```rust,ignore
let socket = Connector::default().allow_plaintext().connect("ws://orders:8080/rpc").await?;
let client = Connection::from_websocket(socket)?;
```

With the `tls` feature, a `wss://` server needs a certificate that is valid for
the host of the URL and that the operating system trusts. On Linux the client
reads the system's CA files, so a minimal container image needs them installed.
TLS uses rustls with the crypto provider that your application installed as the
default, and otherwise aws-lc-rs. Building the feature compiles aws-lc-rs, which
needs a C compiler.

For a private CA or a client certificate, pass a `rustls::ClientConfig` to
`Connector::tls_config`. It replaces the checks of the operating system, and the
certificate of the server must still be valid for the host of the URL. The
`rustls` feature of `kelson-websocket` is enough for this and builds neither
aws-lc-rs nor the platform verifier. Enable a crypto provider on your `rustls`
dependency and pass it to `ClientConfig::builder_with_provider`. Leave `h2` out
of the ALPN protocols or the server can choose it and the upgrade fails.

For a proxy, open and encrypt the stream yourself, upgrade it with
`Connector::connect_stream` and your `wss://` URL, and pass the socket to
`Connection::from_websocket`. This needs only the `websocket` feature. Set
`TCP_NODELAY` on the TCP stream, as `websocket::connect` does.
`Connector::connect_stream` does not encrypt anything itself. If you show a client
certificate on such a stream, a TLS 1.3 server can refuse it after your handshake
is over. `Connector::connect_stream` then returns `WebSocketError::Io` with an
error of the kind `InvalidData`. Check for it before you convert the error. A
`ConnectionError` reports this as `Unavailable`, like a lost connection.

Convert connection failures with `.map_err(ConnectionError::from)` to use
the same retry and error classification as the JSON-RPC driver.

- A `wss://` URL without a port uses 443, and a `ws://` URL uses 80.
- Each address of the host gets 5 seconds to accept the TCP connection before the
  next one is tried. The DNS lookup, the TLS handshake and the upgrade have no
  deadline, so wrap the call in `timeout`. Make that limit longer than 5 seconds
  for each address plus the time of the handshake and the upgrade, or it can end
  before the last address is tried.
- A TLS failure that the next attempt would likely meet again, such as an
  untrusted certificate, has the kind `Internal`. A connection that drops during
  the handshake is `Unavailable`. A server without TLS that closes without
  answering, such as `WebSocket::accept` on a plain stream, looks like a dropped
  connection.
- No Origin header is sent. For a server that requires one, add it with
  `with_header("Origin", ...)`.
- Redirects are not followed.
- The native `Connection` driver also [sends close codes](#close-a-websocket) for
  WebSocket violations. It ends the connection without a close frame on a
  binary message, a JSON-RPC codec error or `Connection::shutdown`. If the driver
  reads a peer close before starting its own handshake, it normally replies
  and reports `ConnectionError::Closed`. If a write fails, the driver reports the
  write error. In either case, `client.on_disconnect().await.peer_close_code()`
  returns the code from any close frame the driver read.
- A binary message becomes `ConnectionError::WebSocket(WebSocketError::Binary)`.
  Invalid RPC text becomes `ConnectionError::Decode`. Both end the connection.
- When the server refuses the upgrade with an HTTP/1.1 response,
  `ConnectionError::upgrade_status` returns its status. A 429 or 503 refusal has the
  kind `Unavailable`, and `CodedError::retry_after` returns its `Retry-After`
  delay if that is given in seconds. The server can ask for any delay, so set
  your own maximum before you wait.
- Set `tungstenite` to `INFO` or `WARN` because `DEBUG` can log close reasons
  and `TRACE` can log upgrade headers and message contents.
  An upgrade refusal retains the status and retry delay. Keep credentials
  out of error messages from any streams you supply.

### Connect from a browser

Enable `websocket` on `kelson-jsonrpc` and build for `wasm32-unknown-unknown`.
The browser manages TLS. Only the `kelson-jsonrpc` dependency above is needed.

```rust
use kelson_jsonrpc::{Connection, websocket};

async fn open(url: &str) -> Result<Connection, Box<dyn std::error::Error>> {
    let socket = websocket::connect(url).await?;
    Ok(Connection::from_websocket(socket)?)
}
```

The browser can queue messages as soon as the socket opens. The constructor
starts the driver on the browser event loop.

- Start `recv`, `try_recv` or `serve` alongside the first send. Until then,
  notifications that find no room in the connection's queue are dropped.
- Up to 1,024 messages wait for the driver within 64 MiB or the message
  limit, whichever is larger. Exceeding either bound ends the connection
  with `ConnectionError::Overflow`.
- A send waits if it would leave more than 4 MiB or the message limit,
  whichever is larger, unsent in the browser.
- The browser hides why a connection failed to open. It supplies `Origin` and
  cookies. You cannot add headers. Authenticate with a cookie or in a message.
- Use `wss://` for remote addresses. The browser connector does not check for
  loopback addresses. Set deadlines with your own timer. There is no keep-alive
  setting. The `io` and `ipc` APIs are native only.
- To reconnect, open a new socket. The browser reports 1005 for a missing
  code and 1006 for a lost connection. In both cases `peer_close_code()`
  returns `None`.

### Wait for a child

Use `client.wait_child().await?` to learn why a child exited, including after
a failed call. It returns `Some(status)` for the direct child and `None` right
away for other transports. You can wait before taking stderr. Waiting leaves
stdin open and the connection usable. Simultaneous and repeated waits return
the same status, even if a descendant still holds stdout open.

Use `tokio::time::timeout` if the child might wait for stdin to close or block
on a full pipe. Cancelling the wait leaves the status available. A later
`shutdown` cleans up and returns the same status. When the driver reads EOF
on stdout, it starts the [shutdown procedure](#stop-the-child-process).

### Stop the child process

On shutdown the connection closes the child's stdin and waits up to 3 seconds for
it to exit. On Unix it then sends SIGTERM and waits up to 3 seconds again, so
shutting down can take 6 seconds. It kills a child that is still running after
that. On Windows it does so after the first wait. Change the 3 seconds with
`ipc::SpawnOptions::default().exit_timeout(limit).spawn(command)?`. Zero kills the child at once.
`shutdown` returns `Some(status)` for the direct child.

When the connection breaks or you drop it, cleanup continues in the
background. A panic in an `inspect_lines` callback skips the grace period.
Dropping the runtime requests immediate termination and can leave the child unreaped. Await `shutdown` before you reuse a file or
port that the child holds. To set a deadline and still get the status afterwards, pin
the future and pass a `&mut` reference to `tokio::time::timeout`.

By default the connection stops only the direct child. If a launcher starts the
server and waits for it, use `ipc::SpawnOptions::default().process_group().spawn(command)?`
and pass the child to `Connection::from_child`.
Dropping the connection without calling `shutdown` also stops the group.
The new group does not receive Ctrl+C directly from the terminal.

On Unix this replaces the command's process group. SIGTERM and SIGKILL go
to the group. If the direct child leaves the group, the connection still sends it
SIGKILL at the deadline. If the child exits before the connection stops it, other
programs may keep running. Once the connection reaps the child it sends no more
signals because the group ID can be reused.

On Windows this replaces the command's creation flags. `kelson-ipc` puts the
suspended child in a Job Object before it starts running. When the direct child
exits, the connection closes the job and kills any programs left in it.

### Read the child's stderr

The child's stderr goes where the command sends it, by default to the stderr of
your program. To write it to a file or discard it, pass the file or
`Stdio::null()` to `command.stderr`. To read it in your program, set
`Stdio::piped()`, take the pipe with `take_stderr` and start reading before the
first call. Until you take the pipe, calls, notifications, replies and receives
fail with `ConnectionError::StderrNotTaken`. Keep reading until the pipe ends. A
child blocks while the pipe is full, and its writes fail once you drop the pipe.

You can still take the pipe after the connection breaks and read what the child
wrote. The connection drains an untaken pipe only after you call `shutdown` or
drop the connection. Until then, a full pipe can block the child.

This example drains the pipe asynchronously and discards its contents. A
blocking write to the parent's stderr could stall the entire runtime if the
output pipe filled up.

```rust
use std::{env, error::Error, process::Stdio, time::Duration};

use kelson_jsonrpc::{Connection, ipc};
use tokio::{process::Command, time::timeout};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let program = env::args_os().nth(1).ok_or("missing child path")?;
    let mut command = Command::new(program);
    command.stderr(Stdio::piped());
    let mut client = Connection::from_child(ipc::spawn(command)?)?;

    // Read before the first call, so that the child cannot block on a full pipe.
    let mut stderr = client.take_stderr().ok_or("missing stderr")?;
    let drain = tokio::spawn(async move {
        tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await
    });

    let call = client.call("hello", ());
    let result: String = timeout(Duration::from_secs(5), call).await??;
    println!("{result}");

    client.shutdown().await?;
    // A process started by the child can keep the pipe open, so limit this wait.
    let _ = timeout(Duration::from_secs(1), drain).await;

    Ok(())
}
```

### Subscribe to a kelson peer

Only negotiate with a server that supports kelson. The following client
expects a Unix socket service that implements `initialize`, `status` and live
subscriptions to `orders`. Use the same dependencies as above on Linux or
macOS. Pass the absolute socket path as the first argument.

```rust
use std::{env, error::Error, time::Duration};

use kelson_jsonrpc::{Connection, extension, ipc, serde_json::Value};
use tokio::time::timeout;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    timeout(Duration::from_secs(10), run()).await?
}

async fn run() -> Result<(), Box<dyn Error>> {
    let path = env::args_os().nth(1).ok_or("missing socket path")?;
    let (reader, writer) = ipc::connect_uds(path).await?.into_split();
    let mut client = Connection::from_io(reader, writer)?;
    client.initialize(extension::initialize()).await?;

    let status: Value = client.call("status", ()).await?;
    println!("{status}");

    let mut orders = client.subscribe(&["orders"], None).await?;
    for _ in 0..3 {
        let event = orders.recv().await?;
        println!("{event}"); // Process the event here.
        // The event holds its sequence number as a string.
        let seq = event["sequence"].as_str().ok_or("missing sequence")?.parse()?;
        orders.ack(seq).await?;
    }

    orders.unsubscribe().await?;

    Ok(())
}
```

The program reads three events and unsubscribes. Acknowledge each event after
processing it. The server may wait for the acknowledgement before sending
the next event.

Both sides advertise `{"version":1,"capabilities":{"kelson":true}}`.
The server sends each CloudEvent as the parameters of `kelson/event`.
Group topics in one subscription and call `unsubscribe` before reusing
the connection. Dropping a live subscription or failing to unsubscribe closes
the connection, and the other calls on it fail too. A drop does not
unsubscribe, because that would end the session's subscription and you could
not resume where it stopped.
If your calls must go on after a subscription ends, open the subscription on a
separate `Connection`.

A subscription does not borrow the `Connection`, so you can move it to another task.
Keep the connection for as long as you read. Once you drop it or call `shutdown`
or [`close_with`](#close-a-websocket), the subscription returns the events that
had arrived and then the error that ended the connection. That error is
`ConnectionError::Closed` unless the connection had already failed.

With `None`, the peer may start at the current end of its log. If the peer
supports replay, use `Connection::resume` with the saved session ID on a fresh
connection to receive events you missed.

Each event of a subscription arrives as a `serde_json::Value`, which
`serde_json::from_value` reads into your type. Match
`ConnectionError::Remote` to inspect a peer failure. Converting it into
`kelson_jsonrpc::error::Error` hides upstream details. Use `RemoteError::propagate`
only when the caller may see the full original error.
After negotiation, `peer_code()` and `peer_retry_after()` expose the peer's
application code and retry hint. Only a local `Unavailable` error forwards the hint.
For typed errors from a negotiated peer, `RemoteError::restore` decodes a Serde enum tagged with
`code` and content `args`. Servers must include `ResponseField::Args`
for variants with fields. Only expose arguments that callers may read.
Arguments keep the JSON the server's values serialize to, so a variant can
declare the server's field types, such as `bool`, `Vec<u32>` or
`Option<String>`. A value nested more than 64 arrays and objects deep arrives
as a string of JSON instead. The renderer omits `args` when an error has no arguments,
and then a struct variant cannot be restored. Use a unit variant for an
error that never carries arguments.

### Find out why a connection ended

The `kind` of a `ConnectionError` separates a lost connection from a mistake. A
connection that was lost or could not be made is `Unavailable`.
`ConnectionError::Busy`, returned while all call slots (256 by default) are occupied, is
`ResourceExhausted`. A wrong setting, a broken protocol or a mistake in your
code is `Internal`. An error that the peer returned is `Unavailable`,
`DeadlineExceeded` or `Internal`, because your own caller did not cause it. Use
`RemoteError::peer_kind` to distinguish a peer's `NotFound` from other failures.
The peer may have run a request sent before the connection was lost, so check
the outcome before you repeat a call with side effects.

`ConnectionError::is_transient` tells whether a new connection may succeed without a
change by you. It is `true` only for a failure of the connection itself, such as
one that broke off, a server that could not be reached or an upgrade that the
server refused with 503. It is never `true` for an error that the peer returned,
so import `kelson_jsonrpc::error::CodedError` and call `remote.kind().client_retry()`
to check the local retry advice. Neither answer says that a call with side effects
is safe to send again.

To watch a connection while another task reads messages, use
`on_disconnect`. It leaves queued messages for `recv` and returns immediately
if the connection has ended. A WebSocket peer can send a code that rules
out another attempt. This loop stops on 1008 (policy violation) even though
`ConnectionError::Closed` is transient.

```rust,ignore
let end = client.on_disconnect().await;
if end.peer_close_code() == Some(1008) || !end.error().is_transient() {
    break;
}
```

The [reconnect example](../../../crates/jsonrpc/examples/reconnect.rs) uses
`is_transient` and `client_retry` to follow a subscription across connections. It requires a nonblank session ID
and confirmation of `from_seq` for a new subscription. The loop limits how long
it waits for an acknowledgement write. It resumes the session, waits longer
after each failure, honors `Retry-After` up to a limit and stops at an error that
connecting again would not fix. Copy the loop and give it your own storage.
