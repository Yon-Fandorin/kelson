use std::sync::Arc;

use tokio::sync::mpsc;

use super::{
    inbound::Inbound,
    outbound::{Completion, Outbound},
    unread::Unread,
};
#[cfg(feature = "websocket")]
use crate::connection::close::Close;
use crate::{
    ConnectionError, Incoming,
    connection::{Limits, Queued, routes::Shared},
};

pub struct Driver {
    pub inbound: Inbound,
    pub outgoing: mpsc::Receiver<Outbound>,
    // What routing inbound messages owes the peer. It has a queue of its own, so that the
    // application's messages cannot take its room.
    pub answers: mpsc::Receiver<Queued<Outbound>>,
    pub unread: Unread,
    // Keeps the flush waiter alive until the terminal error is recorded.
    pub completion: Completion,
}

impl Driver {
    pub fn new(
        shared: Arc<Shared>,
        limits: Limits,
        incoming: mpsc::Sender<Queued<Incoming>>,
        outgoing: mpsc::Receiver<Outbound>,
        unread: mpsc::UnboundedReceiver<Vec<Queued<Incoming>>>,
    ) -> Self {
        let (inbound, answers) = Inbound::new(shared, limits, incoming);

        Self {
            inbound,
            outgoing,
            answers,
            unread: Unread::new(limits.message, unread),
            completion: Completion::default(),
        }
    }

    pub async fn run(
        shared: &Shared,
        drive: impl Future<Output = Result<(), ConnectionError>>,
    ) -> Result<(), ConnectionError> {
        tokio::select! {
            biased;
            _ = shared.stop.notified() => Err(ConnectionError::Closed),
            result = drive => result,
        }
    }

    // Record the failure after releasing the socket and before waking a waiting sender.
    #[cfg(feature = "websocket")]
    pub fn finish_socket(
        &self,
        result: Result<(), ConnectionError>,
        peer_close_code: Option<u16>,
        closing: &mut mpsc::Receiver<Close>,
    ) {
        if let Err(error) = &result {
            self.inbound
                .shared
                .close_with_code(error.clone(), peer_close_code);
        }

        // The current write or read may have failed before the writer took the request.
        if let Ok((_, _, done)) = closing.try_recv() {
            let _ = done.send(result);
        }
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        self.inbound.shared.close(ConnectionError::Closed);
    }
}

// Takes the next message to write, or `None` once the connection can send no more.
pub async fn next_outbound(
    outgoing: &mut mpsc::Receiver<Outbound>,
    answers: &mut mpsc::Receiver<Queued<Outbound>>,
    unread: &mut Unread,
) -> Option<Outbound> {
    tokio::select! {
        outbound = outgoing.recv() => outbound,
        Some(answer) = answers.recv() => Some(answer.into_item()),
        Some(answer) = unread.next_answer() => Some(answer),
    }
}
