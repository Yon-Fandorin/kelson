//! Shared peers, messages and synchronization for inbound tests.

use std::{num::NonZeroUsize, time::Duration};

#[cfg(feature = "websocket")]
use kelson_jsonrpc::websocket::{Connector, WebSocket};
use kelson_jsonrpc::{
    Connection, ConnectionBuilder, ConnectionError, Id, Incoming, Message, NdjsonReader,
    NdjsonWriter, RawJson,
};
use serde_json::{Value, json};
use tokio::io;

pub const LIMIT: Duration = Duration::from_secs(5);

// Room for every message of a test, so that no write waits for the reader.
pub const PIPE_CAPACITY: usize = 1 << 20;

// Returns two clients connected to each other, once for each framing. `builder` makes the second
// client of each pair, which receives what the first one sends.
pub async fn connected_pairs(
    builder: ConnectionBuilder,
) -> Vec<(&'static str, Connection, Connection)> {
    let (near, far) = io::duplex(PIPE_CAPACITY);
    let (reader, writer) = io::split(near);
    let first = Connection::from_io(reader, writer).unwrap();
    let (reader, writer) = io::split(far);
    let second = builder.clone().build_from_io(reader, writer).unwrap();
    #[cfg_attr(not(feature = "websocket"), expect(unused_mut))]
    let mut pairs = vec![("NDJSON", first, second)];

    #[cfg(feature = "websocket")]
    {
        let (near, far) = io::duplex(PIPE_CAPACITY);
        let (first, second) = tokio::join!(
            Connector::default().connect_stream(near, "ws://localhost/"),
            WebSocket::accept(far, &[])
        );
        pairs.push((
            "WebSocket",
            Connection::from_websocket(first.unwrap()).unwrap(),
            builder.build_from_websocket(second.unwrap()).unwrap(),
        ));
    }

    pairs
}

// Returns a client over NDJSON and the two halves of its peer.
pub fn raw_peer(
    builder: ConnectionBuilder,
    pipe: usize,
) -> (
    Connection,
    NdjsonReader<io::DuplexStream>,
    NdjsonWriter<io::DuplexStream>,
) {
    let (reader, tx) = io::duplex(pipe);
    let (rx, writer) = io::duplex(pipe);

    (
        builder.build_from_io(reader, writer).unwrap(),
        NdjsonReader::new(rx),
        NdjsonWriter::new(tx),
    )
}

// Returns the content of a message that holds `value`.
pub fn raw(value: Value) -> RawJson {
    RawJson::new(&value).unwrap()
}

// Returns a notification of `method` with `params`, for `Connection::notify`.
pub fn call_of(method: &str, params: Value) -> Value {
    json!({"method": method, "params": params})
}

pub fn capacity(messages: usize) -> NonZeroUsize {
    NonZeroUsize::new(messages).unwrap()
}

pub fn request(id: Id) -> Message {
    Message::Request {
        id,
        method: "a".into(),
        params: None,
    }
}

pub fn note(n: u64) -> Message {
    Message::Notification {
        method: "note".into(),
        params: Some(raw(json!([n]))),
    }
}

// Returns the request or notification a connection should receive from the raw peer.
pub fn incoming(message: Message) -> Incoming {
    Incoming::try_from(message).expect("expected a request or notification")
}

// Returns `count` calls that each carry their own number.
pub fn jobs(
    caller: &Connection,
    count: u64,
) -> impl Iterator<Item = impl Future<Output = Result<Value, ConnectionError>>> {
    (0..count).map(|n| caller.call("job", json!([n])))
}

// Answers the next request with the name of its method.
pub async fn echo_method(server: &Connection) {
    let Incoming::Request { id, method, .. } = server.recv().await.unwrap() else {
        panic!("expected a request")
    };
    server.respond(id, Ok(json!(method))).await.unwrap();
}

// Ends once `server` has read everything that `caller` had queued, without relying on time: the
// reply to the server's own request travels behind it.
pub async fn barrier(caller: &Connection, server: &Connection) {
    let (result, ()) = tokio::join!(server.call::<Value>("barrier", ()), echo_method(caller));

    result.unwrap();
}
