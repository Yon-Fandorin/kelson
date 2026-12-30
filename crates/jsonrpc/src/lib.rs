#![cfg_attr(docsrs, feature(doc_cfg))]

//! Encode and decode one [JSON-RPC 2.0](https://www.jsonrpc.org/specification)
//! message at a time. Either peer can initiate a call without a handshake.
//!
//! This example handles an unknown method. Put it in `src/main.rs` of a binary
//! that depends on `kelson-jsonrpc` and run `cargo run`.
//!
//! ```
//! use kelson_jsonrpc::{CodecError, Message, ProtocolError, decode, encode};
//!
//! fn main() -> Result<(), CodecError> {
//!     let input = br#"{"jsonrpc":"2.0","method":"missing","id":"a"}"#;
//!     let Message::Request { id, .. } = decode(input)? else {
//!         return Err(CodecError::InvalidMessage);
//!     };
//!
//!     let reply = Message::Failure {
//!         id,
//!         error: ProtocolError::MethodNotFound.into(),
//!     };
//!     let text = encode(&reply)?;
//!     assert_eq!(decode(text.as_bytes())?, reply);
//!
//!     Ok(())
//! }
//! ```
//!
//! Pass a complete message to [`decode`] without transport framing. Batch arrays are
//! unsupported. The codec never sends a reply. When handling requests, use
//! [`ProtocolError::ParseError`] for invalid JSON and [`ProtocolError::InvalidRequest`]
//! for a malformed request. Never reply to notifications or responses.
//! A failed decode leaves no state. Start again at the next message boundary.
//!
//! Params and results are [`RawJson`], the JSON text as it arrived, until you name a type. Read a
//! request or notification as your own enum with [`Message::parse`], write one with
//! [`Message::request`] or [`Message::notification`], and read a result with [`RawJson::parse`].
//! The codec still checks the content as it arrives: its syntax, its nesting, and that every
//! number and string can be read.
//!
//! Use integer IDs without a fraction or exponent. The codec rejects `-0`.
//! Prefer strings for IDs that exceed a peer's integer precision. Numbers and object keys follow
//! [`serde_json`].
//!
//! This crate turns on the `raw_value` feature of `serde_json`, which Cargo then turns on for
//! every crate of your program. The feature reserves the object key
//! `$serde_json::private::RawValue`, so keep it out of your data. The codec refuses params and
//! results with an object whose first key it is, and does not send such error data.
//! `Connection` closes the connection when a peer sends such params or results. Without its
//! `preserve_order` feature, [`serde_json::Value`] writes keys in sorted order, which puts this
//! one before any key that starts with a letter or digit, wherever it was inserted. Reading such
//! an object into a `Value` gives the JSON in the key's string. That fails if the key holds
//! anything else, or if other members follow. With `arbitrary_precision`,
//! avoid the key `$serde_json::private::Number` too.
//!
//! ## Features
//!
//! Without features you can use the messages, codec and [`extension`] on both targets.
//! The default `io` feature adds native Tokio connections over NDJSON streams.
//! Enable `ipc` for child processes, stdio and Unix sockets on Linux and macOS.
//! Enable `websocket` independently on either target. Open the socket with
//! `websocket::connect` and pass it to `Connection::from_websocket`. The driver
//! starts on the current Tokio runtime or the browser event loop.
//!
//! Connections start in plain JSON-RPC mode. Use `Connection::initialize` only for
//! kelson peers. Run `recv` alongside `call` when the peer can send requests or notifications.
//! Set deadlines with `tokio::time::timeout` or a browser timer. Cancelling a call stops
//! waiting for the result. A queued write may still reach the peer.
//!
//! Reconnect explicitly after a disconnect. `Connection::on_disconnect` reports the first failure.
//! Check the outcome before retrying operations with side effects. A silent WebSocket failure
//! can go undetected unless you set `websocket::Connector::keep_alive_timeout` on a native
//! connection. `ConnectionError::is_transient` tells whether reconnecting may help. The `reconnect`
//! example follows a subscription across connections.
#![cfg_attr(
    all(
        feature = "io",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ),
    doc = r#"
## Newline-delimited JSON

Keep one [`NdjsonReader`] per input and one [`NdjsonWriter`] per output.
This example uses `kelson-jsonrpc` and `tokio` with `macros` and `rt`.

```
use kelson_jsonrpc::{FrameError, Message, NdjsonReader, NdjsonWriter};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), FrameError> {
    let mut bytes = Vec::new();
    let note = Message::Notification { method: "ready".into(), params: None };
    NdjsonWriter::new(&mut bytes).send(&note).await?;

    let mut reader = NdjsonReader::new(bytes.as_slice());
    assert_eq!(reader.recv().await?, Some(note));
    assert_eq!(reader.recv().await?, None);

    Ok(())
}
```
"#
)]
#![cfg_attr(
    all(
        feature = "ipc",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ),
    doc = r#"
## Local connections

Pass the streams from [`ipc::stdio`] to [`Connection::from_io`]. On Linux
and macOS, `ipc::UdsListener::accept` and `ipc::connect_uds` check the peer's
user ID. Call `into_split` on the stream and pass both halves to [`Connection::from_io`].
To run a child, pass the result of [`ipc::spawn`] to [`Connection::from_child`].
"#
)]
// Run the package README examples.
#![cfg_attr(doctest, doc = include_str!("../README.md"))]

mod codec;
#[cfg(any(
    all(
        feature = "io",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ),
    feature = "websocket"
))]
mod connection;
pub mod extension;
mod failure;
#[cfg(all(
    feature = "io",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
mod ndjson;
mod nesting;
mod parsed;
mod protocol;
mod raw_json;

pub use kelson_error as error;
#[cfg(all(
    feature = "ipc",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
pub use kelson_ipc as ipc;
#[cfg(feature = "websocket")]
pub use kelson_websocket as websocket;
pub use serde;
pub use serde_json;
#[cfg(any(
    all(
        feature = "io",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ),
    feature = "websocket"
))]
pub use tokio;

#[cfg(any(
    all(
        feature = "io",
        not(all(target_arch = "wasm32", target_os = "unknown"))
    ),
    feature = "websocket"
))]
pub use self::connection::{
    CallStream, Connection, ConnectionBuilder, ConnectionError, Disconnect, Subscription,
    TryRecvError,
};
#[cfg(all(
    feature = "io",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
pub use self::ndjson::{FrameError, Line, NdjsonReader, NdjsonWriter};
pub use self::{
    codec::{CodecError, InvalidMessageLimit, MAX_MESSAGE_SIZE, MessageLimit, decode, encode},
    failure::{JsonRpcError, RemoteError},
    protocol::{Id, Incoming, Message, ProtocolError},
    raw_json::RawJson,
};
