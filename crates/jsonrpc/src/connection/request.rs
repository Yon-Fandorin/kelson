use std::thread;

use tokio::sync::{
    mpsc::{self, error::TryRecvError},
    oneshot,
};

use super::{
    Link, Queued,
    answers::cancellation,
    driver::Outbound,
    routes::{Pending, ReplyMode},
};
use crate::{ConnectionError, Id, Incoming, Message, RawJson};

// A request that waits for its reply. Dropping it gives the call up.
pub struct SentRequest {
    link: Link,
    pub id: Id,
    reply: oneshot::Receiver<Result<RawJson, ConnectionError>>,
    // A stream abandons its request before discarding unread messages.
    abandoned: bool,
}

impl Link {
    pub async fn request(
        &self,
        method: &str,
        params: Option<RawJson>,
        mode: ReplyMode,
    ) -> Result<RawJson, ConnectionError> {
        self.send_request(method, params, mode).await?.reply().await
    }

    // Registers a request and queues it for the transport. Cancelling this future sends nothing.
    pub async fn send_request(
        &self,
        method: &str,
        params: Option<RawJson>,
        mode: ReplyMode,
    ) -> Result<SentRequest, ConnectionError> {
        self.shared.check_open()?;
        let slot = self
            .outgoing
            .reserve()
            .await
            .map_err(|_| self.shared.failure())?;
        let (reply, result) = oneshot::channel();
        let pending = Pending::new(reply, mode);
        let id = self.shared.allocate()?;
        // Encode from a temporary so only the bytes wait for the reply.
        let message = self.limit.encode(&Message::Request {
            id: id.clone(),
            method: method.into(),
            params,
        })?;

        let request = SentRequest {
            link: self.clone(),
            id: id.clone(),
            reply: result,
            abandoned: false,
        };
        let plain_stream = self.shared.register(id, pending)?;
        slot.send(Outbound::request(message, plain_stream));

        Ok(request)
    }
}

impl SentRequest {
    pub async fn reply(mut self) -> Result<RawJson, ConnectionError> {
        (&mut self.reply).await.map_err(|_| self.link.failure())?
    }

    // Returns how the call ended, without waiting. Call it only once the queue of a call stream
    // has closed, which happens after the reply is sent or the connection has failed.
    pub fn outcome(&mut self) -> Result<RawJson, ConnectionError> {
        self.reply.try_recv().map_err(|_| self.link.failure())?
    }

    // Discards what a dropped call stream left unread, and leaves the requests among it to the
    // driver, which answers them so that the peer does not wait.
    pub fn discard(&mut self, messages: &mut mpsc::Receiver<Queued<Incoming>>) {
        // The call goes first, so that what arrives from now on goes to `Connection::recv`.
        self.abandon();
        messages.close();
        let mut requests = Vec::new();
        loop {
            match messages.try_recv() {
                Ok(message) if message.is_request() => requests.push(message),
                Ok(_) => {},
                // The driver has reserved a place in the closed queue and is about to fill it.
                Err(TryRecvError::Empty) => thread::yield_now(),
                Err(TryRecvError::Disconnected) => break,
            }
        }

        if !requests.is_empty() {
            // Without a driver the connection has ended, and nobody waits for an answer.
            let _ = self.link.unread.send(requests);
        }
    }

    // Stops waiting for the reply, and asks a peer with the extensions to cancel the request if
    // queue space permits. Does nothing once the call has ended.
    fn abandon(&mut self) {
        if self.abandoned {
            return;
        }

        self.abandoned = true;
        let pending = self.link.shared.remove_pending(&self.id);
        // Encode only when the queue has room. A limit that fits negotiation also fits
        // the cancellation of any ID this connection allocates.
        if pending.is_some()
            && self.link.shared.negotiated()
            && let Ok(slot) = self.link.outgoing.try_reserve()
            && let Ok(message) =
                cancellation(&self.id).and_then(|message| self.link.limit.encode(&message))
        {
            slot.send(Outbound::new(message, None));
        }
    }
}

impl Drop for SentRequest {
    fn drop(&mut self) {
        self.abandon();
    }
}
