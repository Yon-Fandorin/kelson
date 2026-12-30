//! Opens in-memory connections and injects faults into the session protocol.

use std::{
    collections::VecDeque,
    io, mem,
    sync::{Arc, Mutex},
    time::Duration,
};

use kelson_jsonrpc::{
    ConnectionError, Message, RawJson, decode, encode, extension,
    serde_json::{Value, json},
    websocket::{WebSocket, WebSocketError},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex},
    sync::watch,
    task::JoinHandle,
    time::{Instant, sleep},
};

use super::feed::{Feed, failure};

// How long after it was sent a late request reaches the server. A client that waits for the answer
// has given up by then.
pub const LATE: Duration = Duration::from_secs(40);

// What a connection does wrong.
#[derive(Clone, Copy)]
pub enum Fault {
    // No TCP connection is made.
    Unreachable,
    // The upgrade is refused with this status line and headers.
    Refused(&'static str),
    // The connection breaks when this request arrives.
    BreakAt(&'static str),
    // This request is read and never answered.
    Ignore(&'static str),
    // This request is answered with an error of this code.
    Answer(&'static str, i64),
    // This request is handled only after `LATE`, and the server does not notice that the client
    // has gone meanwhile.
    Late(&'static str),
    // `subscribe` starts somewhere else than asked.
    StartElsewhere,
    // The subscription reply omits the starting sequence.
    NoPosition,
    // The server assigns a blank session ID.
    BlankSession,
    // The server stops reading after it sends the first event.
    BlockAck,
}

// In-memory server that keeps one session and its events across several connections.
pub struct Server {
    feed: Mutex<Feed>,
    appended: watch::Sender<()>,
    cut: watch::Sender<()>,
    connections: Mutex<Vec<JoinHandle<()>>>,
    // What the next connections do wrong. After them, they do what `then` says.
    faults: Mutex<VecDeque<Fault>>,
    then: Mutex<Option<Fault>>,
    // The time of each attempt to connect.
    opened: watch::Sender<Vec<Instant>>,
    // The requests and acknowledgements that arrived.
    received: watch::Sender<Vec<String>>,
}

impl Server {
    pub fn start() -> Arc<Self> {
        Arc::new(Self {
            feed: Mutex::default(),
            appended: watch::Sender::default(),
            cut: watch::Sender::default(),
            connections: Mutex::default(),
            faults: Mutex::default(),
            then: Mutex::default(),
            opened: watch::Sender::default(),
            received: watch::Sender::default(),
        })
    }

    // Makes the next connections fail, one in each way.
    pub fn fail(&self, faults: impl IntoIterator<Item = Fault>) {
        self.faults.lock().unwrap().extend(faults);
    }

    pub fn always_fail(&self, fault: Fault) {
        *self.then.lock().unwrap() = Some(fault);
    }

    pub fn open(self: &Arc<Self>) -> Result<DuplexStream, ConnectionError> {
        self.opened.send_modify(|times| times.push(Instant::now()));
        let next = self.faults.lock().unwrap().pop_front();
        let fault = next.or(*self.then.lock().unwrap());
        if matches!(fault, Some(Fault::Unreachable)) {
            let refused = io::Error::from(io::ErrorKind::ConnectionRefused);

            return Err(WebSocketError::Connect(Arc::new(refused)).into());
        }

        // The acknowledgement cannot fit in 32 bytes.
        let capacity = if matches!(fault, Some(Fault::BlockAck)) {
            32
        } else {
            65536
        };
        let (near, far) = duplex(capacity);
        let peer = self.attempt_count();
        let connection = tokio::spawn(Arc::clone(self).serve(far, peer, fault));
        self.connections.lock().unwrap().push(connection);

        Ok(near)
    }

    // Appends the events with the sequences `first` to `last`.
    pub fn append(&self, first: u64, last: u64) {
        self.feed.lock().unwrap().append(first, last, true);
        self.appended.send_replace(());
    }

    // Appends events of a topic that the loop does not follow.
    pub fn append_unrelated(&self, first: u64, last: u64) {
        self.feed.lock().unwrap().append(first, last, false);
        self.appended.send_replace(());
    }

    // Breaks every connection and waits until the server has noticed.
    pub async fn cut(&self) {
        self.cut.send_replace(());
        let connections = mem::take(&mut *self.connections.lock().unwrap());
        for connection in connections {
            connection.await.unwrap();
        }
    }

    // Ends every connection at once, as when the server exits abruptly. No session is left in an
    // orderly way, so its expiry counts from the last saved contact.
    pub async fn crash(&self) {
        let connections = mem::take(&mut *self.connections.lock().unwrap());
        for connection in connections {
            connection.abort();
            // A connection that had already ended is not cancelled, and a panic still shows.
            if let Err(error) = connection.await {
                assert!(error.is_cancelled(), "{error}");
            }
        }
    }

    // Expires the session after the test has cut its connection.
    pub fn expire(&self) {
        self.feed.lock().unwrap().expire();
    }

    pub fn prune(&self) -> u64 {
        self.feed.lock().unwrap().prune()
    }

    // Waits until `note` has arrived.
    pub async fn arrived(&self, note: &str) {
        let mut received = self.received.subscribe();
        received
            .wait_for(|received| received.iter().any(|one| one == note))
            .await
            .unwrap();
    }

    // Waits for the `n`th attempt to connect and returns the time of each attempt.
    pub async fn attempts(&self, n: usize) -> Vec<Instant> {
        let mut opened = self.opened.subscribe();

        opened
            .wait_for(|times| times.len() >= n)
            .await
            .unwrap()
            .clone()
    }

    pub fn received(&self) -> Vec<String> {
        self.received.borrow().clone()
    }

    pub fn attempt_count(&self) -> usize {
        self.opened.borrow().len()
    }

    async fn serve(self: Arc<Self>, stream: DuplexStream, peer: usize, fault: Option<Fault>) {
        if let Some(Fault::Refused(head)) = fault {
            refuse(stream, head).await;
            return;
        }

        let mut appended = self.appended.subscribe();
        let mut cut = self.cut.subscribe();
        let mut socket = WebSocket::accept(stream, &[]).await.unwrap();
        loop {
            let next = self.feed.lock().unwrap().next_event(peer);
            if let Some(event) = next {
                if socket.send_text(encode(&event).unwrap()).await.is_err() {
                    break;
                }

                if matches!(fault, Some(Fault::BlockAck)) {
                    let _ = cut.changed().await;
                    break;
                }
            }

            let message = tokio::select! {
                message = socket.recv_text() => message,
                _ = appended.changed() => continue,
                _ = cut.changed() => break,
            };

            let Ok(Some(text)) = message else { break };
            let message = decode(text.as_bytes()).unwrap();
            self.note(&message);
            let reply = match (&message, fault) {
                // The client sends it for a call that it gives up. Session requests finish at
                // once, so there is nothing to cancel.
                (Message::Notification { method, .. }, _) if method == extension::CANCEL => None,
                (Message::Request { method, .. }, Some(Fault::BreakAt(at))) if method == at => {
                    break;
                },
                (Message::Request { method, .. }, Some(Fault::Ignore(at))) if method == at => None,
                (Message::Request { id, method, .. }, Some(Fault::Answer(at, code)))
                    if method == at =>
                {
                    Some(failure(id.clone(), code))
                },
                (Message::Request { method, .. }, Some(Fault::Late(at))) if method == at => {
                    sleep(LATE).await;
                    self.feed.lock().unwrap().handle(peer, message);
                    let _ = cut.changed().await;
                    break;
                },
                (Message::Request { id, method, .. }, Some(Fault::BlankSession))
                    if method == extension::INITIALIZE =>
                {
                    let mut reply = extension::initialize();
                    reply["session_id"] = json!("  ");

                    Some(Message::Success {
                        id: id.clone(),
                        result: RawJson::new(&reply).unwrap(),
                    })
                },
                (
                    Message::Request { method, .. },
                    Some(Fault::StartElsewhere | Fault::NoPosition),
                ) if method == extension::SUBSCRIBE => {
                    let mut reply = self.feed.lock().unwrap().handle(peer, message);
                    if let Some(Message::Success { result, .. }) = &mut reply {
                        let changed = if matches!(fault, Some(Fault::NoPosition)) {
                            Value::Null
                        } else {
                            json!({"from_seq": 9})
                        };
                        *result = RawJson::new(&changed).unwrap();
                    }

                    reply
                },
                _ => self.feed.lock().unwrap().handle(peer, message),
            };

            if let Some(reply) = reply
                && socket.send_text(encode(&reply).unwrap()).await.is_err()
            {
                break;
            }
        }

        self.feed.lock().unwrap().disconnected(peer);
    }

    fn note(&self, message: &Message) {
        let (method, params) = match message {
            Message::Request { method, params, .. } => (method, params),
            Message::Notification { method, params } => (method, params),
            _ => return,
        };

        let params = params.as_ref().map(|p| p.parse::<Value>().unwrap());
        let param = |name| params.as_ref().map_or(Value::Null, |p| p[name].clone());
        let note = match method.as_str() {
            extension::INITIALIZE if param("session_id").is_null() => "initialize".to_owned(),
            extension::INITIALIZE => "resume".to_owned(),
            extension::SUBSCRIBE => format!("subscribe {}", param("from_seq")),
            extension::ACK => format!("ack {}", param("seq")),
            other => other.to_owned(),
        };

        self.received.send_modify(|received| received.push(note));
    }
}

async fn refuse(mut stream: DuplexStream, head: &str) {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(stream.read_u8().await.unwrap());
    }

    let response = format!("HTTP/1.1 {head}Content-Length: 0\r\n\r\n");
    stream.write_all(response.as_bytes()).await.unwrap();
}
