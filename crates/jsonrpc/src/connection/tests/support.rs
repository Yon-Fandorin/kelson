use std::time::Duration;

use serde_json::{Value, json};
use tokio::{io, runtime::Handle};

use crate::{
    Id, Message, NdjsonReader, NdjsonWriter, RawJson,
    connection::{Limits, Session, inspect::LineInspector},
    extension,
};

pub const LIMIT: Duration = Duration::from_secs(5);

// Room for two of the messages that carry `TEXT` bytes, and not for three.
pub const BUDGET: usize = 3000;

pub const TEXT: usize = 1000;

pub const PIPE_CAPACITY: usize = 1 << 20;

pub struct Peer {
    reader: NdjsonReader<io::DuplexStream>,
    pub writer: NdjsonWriter<io::DuplexStream>,
}

// `written` is the room of the pipe that carries what the connection writes.
pub fn connect_with(limits: Limits, written: usize) -> (Session, Peer) {
    start(limits, written, Default::default())
}

pub fn start(limits: Limits, written: usize, inspect: LineInspector) -> (Session, Peer) {
    let (reader, tx) = io::duplex(PIPE_CAPACITY);
    let (rx, writer) = io::duplex(written);
    let connection = Session::start(&Handle::current(), limits, move |driver| async move {
        driver.ndjson(reader, writer, false, inspect).await;

        Ok(None)
    });

    let peer = Peer {
        reader: NdjsonReader::new(rx),
        writer: NdjsonWriter::new(tx),
    };

    (connection, peer)
}

// Returns the content of a message that holds `value`.
pub fn raw(value: Value) -> RawJson {
    RawJson::new(&value).unwrap()
}

impl Peer {
    pub async fn request(&mut self, id: u64, text: usize) {
        self.send(Message::Request {
            id: Id::Number(id.into()),
            method: "a".into(),
            params: Some(raw(json!(["x".repeat(text)]))),
        })
        .await;
    }

    pub async fn notify(&mut self, method: &str, params: Value) {
        self.send(Message::Notification {
            method: method.into(),
            params: Some(raw(params)),
        })
        .await;
    }

    pub async fn progress(&mut self, id: &Id) {
        let item = Value::String("x".repeat(TEXT));
        self.send(extension::progress(id, item).unwrap()).await;
    }

    pub async fn reply(&mut self, id: Id) {
        let result = RawJson::default();
        self.send(Message::Success { id, result }).await;
    }

    pub async fn send(&mut self, message: Message) {
        self.writer.send(&message).await.unwrap();
    }

    // Returns the ID of the request that the connection sent.
    pub async fn called(&mut self) -> Id {
        match self.next().await {
            Message::Request { id, .. } => id,
            other => panic!("expected a request, got {other:?}"),
        }
    }

    // Returns the ID of the request that the connection refused.
    pub async fn refused(&mut self) -> Id {
        match self.next().await {
            Message::Failure { id, .. } => id,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    pub async fn next(&mut self) -> Message {
        self.reader.recv().await.unwrap().unwrap()
    }
}
