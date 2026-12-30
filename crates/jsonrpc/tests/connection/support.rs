use std::time::Duration;

use kelson_jsonrpc::{
    Connection, ConnectionBuilder, Id, Message, NdjsonReader, NdjsonWriter, RawJson,
};
use serde_json::{Value, json};
use tokio::io::{self, DuplexStream};

pub const LIMIT: Duration = Duration::from_secs(5);

pub fn pair(
    capacity: usize,
) -> (
    Connection,
    NdjsonReader<DuplexStream>,
    NdjsonWriter<DuplexStream>,
) {
    let (client, reader, tx) = pair_with(Connection::builder(), capacity);

    (client, reader, NdjsonWriter::new(tx))
}

// The peer's writer is the raw stream, for tests that write bytes of their own.
pub fn pair_with(
    builder: ConnectionBuilder,
    capacity: usize,
) -> (Connection, NdjsonReader<DuplexStream>, DuplexStream) {
    let (reader, tx) = io::duplex(capacity);
    let (rx, writer) = io::duplex(capacity);

    (
        builder.build_from_io(reader, writer).unwrap(),
        NdjsonReader::new(rx),
        tx,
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

pub async fn request(reader: &mut NdjsonReader<DuplexStream>) -> (Id, String) {
    match reader.recv().await.unwrap() {
        Some(Message::Request { id, method, .. }) => (id, method),
        other => panic!("expected a request, got {other:?}"),
    }
}

pub async fn succeed(writer: &mut NdjsonWriter<DuplexStream>, id: Id, result: Value) {
    let result = raw(result);
    writer.send(&Message::Success { id, result }).await.unwrap();
}
