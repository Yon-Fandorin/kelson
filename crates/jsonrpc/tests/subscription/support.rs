use std::time::Duration;

use kelson_jsonrpc::{
    Connection, ConnectionBuilder, Id, JsonRpcError, Message, NdjsonReader, NdjsonWriter, RawJson,
    Subscription, extension,
};
use serde_json::{Value, json};
use tokio::{
    io::{self, DuplexStream},
    time::timeout,
};

pub const LIMIT: Duration = Duration::from_secs(5);

pub struct Peer {
    pub reader: NdjsonReader<DuplexStream>,
    pub writer: NdjsonWriter<DuplexStream>,
}

pub fn pair() -> (Connection, Peer) {
    pair_with(Connection::builder())
}

pub fn pair_with(builder: ConnectionBuilder) -> (Connection, Peer) {
    let (reader, tx) = io::duplex(4096);
    let (rx, writer) = io::duplex(4096);
    let peer = Peer {
        reader: NdjsonReader::new(rx),
        writer: NdjsonWriter::new(tx),
    };

    (builder.build_from_io(reader, writer).unwrap(), peer)
}

// Returns the content of a message that holds `value`.
pub fn raw(value: Value) -> RawJson {
    RawJson::new(&value).unwrap()
}

impl Peer {
    pub async fn negotiate(&mut self, client: &mut Connection) {
        let accept = async {
            let id = self
                .request("initialize", Some(extension::initialize()))
                .await;
            self.reply(id, extension::initialize()).await;
        };

        let (result, ()) = tokio::join!(client.initialize(extension::initialize()), accept);
        result.unwrap();
    }

    pub async fn subscribe(&mut self, client: &Connection) -> Subscription {
        let accept = async {
            let id = self
                .request(extension::SUBSCRIBE, Some(json!({"topics":["a"]})))
                .await;
            self.reply(id, Value::Null).await;
        };

        let (result, ()) = tokio::join!(client.subscribe(&["a"], None), accept);

        result.unwrap()
    }

    pub async fn request(&mut self, name: &str, expected: Option<Value>) -> Id {
        let (id, method, params) = match self.reader.recv().await.unwrap() {
            Some(Message::Request { id, method, params }) => (id, method, params),
            other => panic!("expected a request, got {other:?}"),
        };

        assert_eq!(method, name);
        assert_eq!(params.map(|params| params.parse().unwrap()), expected);

        id
    }

    pub async fn notification(&mut self, name: &str, expected: Value) {
        let note = Message::Notification {
            method: name.into(),
            params: Some(raw(expected)),
        };
        assert_eq!(self.reader.recv().await.unwrap(), Some(note));
    }

    // Runs an operation and fails if a message reaches the peer before it ends. A message queued
    // as it ends is still unwritten, so callers also check what the peer reads next.
    pub async fn not_sent<T>(&mut self, operation: impl Future<Output = T>) -> T {
        tokio::select! {
            // The reader goes first, so that a message flushed before the operation ends is seen.
            biased;
            received = self.reader.recv() => panic!("sent to the peer: {received:?}"),
            result = operation => result,
        }
    }

    // The deadline is shorter than the tests' own, so that the failure names its cause.
    pub async fn expect_eof(&mut self, case: &str) {
        let next = timeout(LIMIT / 2, self.reader.recv())
            .await
            .unwrap_or_else(|_| panic!("{case}: the client left the transport open"));
        assert_eq!(next.unwrap(), None, "{case}");
    }

    pub async fn reply(&mut self, id: Id, result: Value) {
        let result = raw(result);
        self.send(Message::Success { id, result }).await;
    }

    pub async fn fail(&mut self, id: Id, error: impl Into<JsonRpcError>) {
        let error = error.into();
        self.send(Message::Failure { id, error }).await;
    }

    pub async fn event(&mut self, event: Value) {
        self.send(Message::Notification {
            method: extension::EVENT.into(),
            params: Some(raw(event)),
        })
        .await;
    }

    pub async fn send(&mut self, message: Message) {
        self.writer.send(&message).await.unwrap();
    }
}
