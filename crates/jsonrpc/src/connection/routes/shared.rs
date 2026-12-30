use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard},
};

use serde_json::Value;
use tokio::sync::{Notify, mpsc, oneshot};

use super::disconnect::Disconnect;
use crate::{
    ConnectionError, Id, Incoming, RawJson,
    connection::{
        Limits,
        budget::{Budget, Queued},
    },
};

pub struct Shared {
    limits: Limits,
    // Shared by the queues for peer messages and subscription events.
    pub budget: Budget,
    // Shared by the queues of call streams only. A notification or an event that finds no room can
    // end the connection, so a slow stream must not use up their room.
    pub stream_budget: Budget,
    routes: Mutex<Routes>,
    pub stop: Notify,
    pub disconnected: Notify,
}

impl Shared {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            budget: Budget::new(limits.receive_buffer_bytes, limits.wait_when_full),
            stream_budget: Budget::new(limits.receive_buffer_bytes, limits.wait_when_full),
            routes: Mutex::default(),
            stop: Notify::new(),
            disconnected: Notify::new(),
        }
    }

    pub fn routes(&self) -> MutexGuard<'_, Routes> {
        self.routes
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    pub fn check_open(&self) -> Result<(), ConnectionError> {
        self.routes().check_open()
    }

    pub fn allocate(&self) -> Result<Id, ConnectionError> {
        self.routes().allocate()
    }

    // Returns the ID to activate at the start of the write, only for a plain stream.
    pub fn register(&self, id: Id, pending: Pending) -> Result<Option<Id>, ConnectionError> {
        let mut routes = self.routes();
        routes.check_open()?;
        // Without the extensions a stream takes every peer message, so two cannot be told apart.
        let takes_peer_messages =
            matches!(pending.mode, ReplyMode::Stream(_)) && !routes.negotiated;
        if takes_peer_messages && routes.plain_stream().is_some() {
            return Err(ConnectionError::AlreadyStreaming);
        }

        if routes.pending.len() >= self.limits.max_concurrent_requests {
            return Err(ConnectionError::Busy);
        }

        let plain_stream = takes_peer_messages.then(|| id.clone());
        if let Some(call) = &plain_stream {
            routes.last_plain_stream = Some(call.clone());
            routes.before_plain_stream = None;
        }

        routes.pending.insert(id, pending);

        Ok(plain_stream)
    }

    pub fn start_plain_stream(&self, id: &Id, queued: usize) {
        let mut routes = self.routes();
        // The application may already have dropped this stream and opened the next.
        if routes.last_plain_stream.as_ref() == Some(id) {
            routes.before_plain_stream = Some(queued);
        }
    }

    pub fn remove_pending(&self, id: &Id) -> Option<Pending> {
        self.routes().pending.remove(id)
    }

    pub fn enable_extensions(&self) {
        self.routes().negotiated = true;
    }

    pub fn negotiated(&self) -> bool {
        self.routes().negotiated
    }

    pub fn start_receiving(&self) {
        self.routes().receiving = true;
    }

    pub fn subscribe(
        &self,
        resuming: bool,
    ) -> Result<mpsc::Receiver<Queued<Value>>, ConnectionError> {
        let mut routes = self.routes();
        routes.check_open()?;
        if resuming && routes.negotiated {
            return Err(ConnectionError::AlreadyNegotiated);
        }

        if routes.events.is_some() {
            return Err(ConnectionError::AlreadySubscribed);
        }

        let (sender, receiver) = mpsc::channel(self.limits.receive_buffer_capacity);
        routes.events = Some(sender);

        Ok(receiver)
    }

    pub fn unsubscribe(&self) {
        let events = self.routes().events.take();
        drop(events);
    }
}

#[derive(Default)]
pub struct Routes {
    next_id: u64,
    pub negotiated: bool,
    // Set by the first `recv` or `try_recv`, even if the queue is empty.
    pub receiving: bool,
    pub pending: HashMap<Id, Pending>,
    // Registration reserves the only plain stream, even while its request waits to be sent.
    last_plain_stream: Option<Id>,
    // Once the driver sends the request, counts down the messages already at the socket.
    pub before_plain_stream: Option<usize>,
    pub events: Option<mpsc::Sender<Queued<Value>>>,
    pub closed: Option<Disconnect>,
}

impl Routes {
    fn check_open(&self) -> Result<(), ConnectionError> {
        match &self.closed {
            Some(end) => Err(end.error().clone()),
            None => Ok(()),
        }
    }

    fn allocate(&mut self) -> Result<Id, ConnectionError> {
        self.check_open()?;
        self.next_id = self.next_id.checked_add(1).ok_or(ConnectionError::Busy)?;

        Ok(Id::String(self.next_id.to_string()))
    }

    // Returns the queue of the call stream with this ID while its call is pending.
    pub fn stream_queue(&self, id: &Id) -> Option<&mpsc::Sender<Queued<Incoming>>> {
        match &self.pending.get(id)?.mode {
            ReplyMode::Stream(stream) => Some(stream),
            ReplyMode::Call | ReplyMode::Resume(_) => None,
        }
    }

    // Returns the call and the queue of the stream that takes the peer's requests and
    // notifications, if one is open.
    pub fn plain_stream(&self) -> Option<(&Id, &mpsc::Sender<Queued<Incoming>>)> {
        let call = self.last_plain_stream.as_ref()?;

        Some((call, self.stream_queue(call)?))
    }
}

pub struct Pending {
    pub reply: oneshot::Sender<Result<RawJson, ConnectionError>>,
    pub mode: ReplyMode,
}

impl Pending {
    pub fn new(reply: oneshot::Sender<Result<RawJson, ConnectionError>>, mode: ReplyMode) -> Self {
        Self { reply, mode }
    }
}

pub enum ReplyMode {
    Call,
    Stream(mpsc::Sender<Queued<Incoming>>),
    Resume(String),
}
