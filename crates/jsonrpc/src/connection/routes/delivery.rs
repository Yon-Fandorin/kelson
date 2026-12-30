//! Delivers messages after routing and handles queues that have no room.

use kelson_error::Kind;
use tokio::sync::mpsc::{self, error::TrySendError};

use super::shared::Shared;
use crate::{
    ConnectionError, Id, Incoming, Message,
    connection::{
        answers::{cancellation, refusal},
        budget::{Budget, Queued},
        size::incoming_bytes,
    },
    extension,
};

impl Shared {
    // A plain stream takes peer requests and notifications until it closes.
    pub async fn enqueue(
        &self,
        incoming: &mpsc::Sender<Queued<Incoming>>,
        mut message: Incoming,
        stream: Option<(Id, mpsc::Sender<Queued<Incoming>>)>,
        receiving: bool,
    ) -> Result<Option<Message>, ConnectionError> {
        let bytes = incoming_bytes(&message);
        if let Some((call, stream)) = stream {
            match self.stream_budget.send(&stream, message, bytes).await {
                Ok(()) => return Ok(None),
                // The application dropped the stream while the message was on its way.
                Err(TrySendError::Closed(held)) => message = held,
                Err(TrySendError::Full(Incoming::Request { id, method, .. })) => {
                    tracing::debug!(
                        target: "kelson_jsonrpc::connection::routes::inbound",
                        ?method,
                        "refused a peer request: no room in the call stream"
                    );

                    return Ok(Some(refusal(id, Kind::ResourceExhausted)));
                },
                // The reader of the stream has to learn of the gap.
                Err(TrySendError::Full(Incoming::Notification { .. })) => {
                    return Ok(self.fail_call(&call, ConnectionError::StreamOverflow));
                },
            }
        }

        let Err(TrySendError::Full(message)) = self.budget.send(incoming, message, bytes).await
        else {
            return Ok(None);
        };

        match message {
            Incoming::Request { id, method, .. } => {
                tracing::debug!(
                    target: "kelson_jsonrpc::connection::routes::inbound",
                    ?method,
                    "refused a peer request: no room to queue it"
                );

                Ok(Some(refusal(id, Kind::ResourceExhausted)))
            },
            // The connection drops excess notifications until the application starts receiving.
            // From then on, the receiver must learn of any gap. Cancellations can always be
            // lost because the peer sends them only when it has room.
            Incoming::Notification { method, .. } if !receiving || method == extension::CANCEL => {
                tracing::debug!(
                    target: "kelson_jsonrpc::connection::routes::inbound",
                    ?method,
                    "dropped a peer notification: no room to queue it"
                );

                Ok(None)
            },
            Incoming::Notification { .. } => Err(ConnectionError::Overflow),
        }
    }

    // Fails one call and returns the cancellation that a peer with the extensions is owed for it.
    // A caller that has given the call up meanwhile cancels it itself.
    pub fn fail_call(&self, id: &Id, error: ConnectionError) -> Option<Message> {
        let call = self.remove_pending(id)?;
        let _ = call.reply.send(Err(error));
        if !self.negotiated() {
            return None;
        }

        cancellation(id).ok()
    }
}

pub async fn deliver<T>(
    budget: &Budget,
    queue: &mpsc::Sender<Queued<T>>,
    item: T,
    bytes: usize,
) -> Result<(), ConnectionError> {
    match budget.send(queue, item, bytes).await {
        Ok(()) | Err(TrySendError::Closed(_)) => Ok(()),
        Err(TrySendError::Full(_)) => Err(ConnectionError::Overflow),
    }
}
