//! Keeps event sequences and the session's acknowledged position across connections.

use std::time::Duration;

use kelson_jsonrpc::{
    Id, JsonRpcError, Message, RawJson, extension,
    serde_json::{Value, json},
};
use tokio::time::Instant;

// How long the test server keeps a disconnected session.
pub const SESSION_EXPIRY: Duration = Duration::from_secs(3600);

// Only orders need payloads. Other topics still advance the sequence.
#[derive(Default)]
pub struct Feed {
    orders: Vec<u64>,
    last: u64,
    pruned: u64,
    session: Option<Session>,
}

struct Session {
    id: String,
    peer: usize,
    contact: Instant,
    // A new session has no position until the client subscribes.
    acked: Option<u64>,
    pending: Option<u64>,
}

impl Feed {
    pub fn append(&mut self, first: u64, last: u64, orders: bool) {
        assert_eq!(first, self.last + 1);
        if orders {
            self.orders.extend(first..=last);
        }

        self.last = last;
    }

    pub fn expire(&mut self) {
        self.session = None;
    }

    // After a crash, only recent contact keeps the saved position alive.
    pub fn prune(&mut self) -> u64 {
        if let Some(session) = &self.session
            && session.contact.elapsed() >= SESSION_EXPIRY
        {
            self.session = None;
        }

        let through = self
            .session
            .as_ref()
            .and_then(|s| s.acked)
            .unwrap_or(self.last);
        let removed = through - self.pruned;
        self.orders.retain(|seq| *seq > through);
        self.pruned = through;

        removed
    }

    pub fn disconnected(&mut self, peer: usize) {
        if let Some(session) = &mut self.session
            && session.peer == peer
        {
            session.contact = Instant::now();
        }
    }

    pub fn next_event(&mut self, peer: usize) -> Option<Message> {
        let session = self.session.as_mut()?;
        if session.peer != peer || session.pending.is_some() {
            return None;
        }

        let after = session.acked?;
        let &seq = self.orders.iter().find(|&&seq| seq > after)?;
        session.pending = Some(seq);

        let event = json!({
            "specversion": "1.0", "source": "/test", "type": "orders",
            "id": seq.to_string(), "sequence": seq.to_string()
        });

        Some(Message::Notification {
            method: extension::EVENT.into(),
            params: Some(RawJson::new(&event).unwrap()),
        })
    }

    pub fn handle(&mut self, peer: usize, message: Message) -> Option<Message> {
        let (id, method, params) = match message {
            Message::Request { id, method, params } => (id, method, params),
            Message::Notification { method, params } => {
                assert_eq!(method, extension::ACK);
                let params: Value = params.unwrap().parse().unwrap();
                let seq = params["seq"].as_u64().unwrap();
                let session = self.session.as_mut().unwrap();
                if session.peer == peer {
                    assert_eq!(session.pending.take(), Some(seq));
                    session.acked = Some(seq);
                    session.contact = Instant::now();
                }

                return None;
            },
            _ => panic!("unexpected response"),
        };

        let params = params.map_or(Value::Null, |params| params.parse().unwrap());
        let Some(value) = self.request(peer, &method, params) else {
            return Some(failure(id, -32602));
        };

        Some(Message::Success {
            id,
            result: RawJson::new(&value).unwrap(),
        })
    }

    fn request(&mut self, peer: usize, method: &str, params: Value) -> Option<Value> {
        if method == extension::INITIALIZE {
            assert!(extension::supports_kelson(&params));
            if let Some(id) = params.get("session_id") {
                let id = id.as_str()?;
                let session = self.session.as_mut().filter(|s| s.id == id)?;
                // Even a delayed resume takes over and replays any unacknowledged event.
                session.peer = peer;
                session.pending = None;
                session.contact = Instant::now();
            } else {
                self.session = Some(Session {
                    id: peer.to_string(),
                    peer,
                    contact: Instant::now(),
                    acked: None,
                    pending: None,
                });
            }

            let session = self.session.as_ref()?;
            let mut reply = extension::initialize();
            reply["session_id"] = json!(session.id);
            reply["subscribed"] = json!(session.acked.is_some());

            return Some(reply);
        }

        let session = self.session.as_mut().filter(|s| s.peer == peer)?;
        session.contact = Instant::now();

        match method {
            extension::SUBSCRIBE => {
                assert_eq!(params["topics"], json!(["orders"]));
                let seq = params["from_seq"].as_u64()?;
                if !(self.pruned..=self.last).contains(&seq) {
                    return None;
                }

                session.acked = Some(seq);

                Some(json!({"from_seq": seq}))
            },
            extension::PING => Some(Value::Null),
            _ => panic!("unexpected request {method}"),
        }
    }
}

pub fn failure(id: Id, code: i64) -> Message {
    Message::Failure {
        id,
        error: JsonRpcError {
            code,
            message: "refused".into(),
            data: None,
        },
    }
}
