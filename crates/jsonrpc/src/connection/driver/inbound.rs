//! Routes incoming messages and queues automatic answers within their own budget.

use std::sync::Arc;

use tokio::sync::mpsc;

use super::outbound::Outbound;
use crate::{
    ConnectionError, Incoming, Message, MessageLimit,
    connection::{
        Limits,
        budget::{Budget, Queued},
        routes::Shared,
        size::message_bytes,
    },
};

// Refusals and cancellations that can wait for the transport. A peer that leaves more of them
// unread, by their number or by the bytes of the receive buffer, loses the connection, because
// reading on would take memory without bound.
const ANSWER_CAPACITY: usize = 1024;

// Takes the messages that the transport reads.
pub struct Inbound {
    pub shared: Arc<Shared>,
    pub limit: MessageLimit,
    incoming: mpsc::Sender<Queued<Incoming>>,
    answers: mpsc::Sender<Queued<Outbound>>,
    // Apart from the budgets of the inbound queues, so that full ones still let refusals wait.
    answer_budget: Budget,
}

impl Inbound {
    pub fn new(
        shared: Arc<Shared>,
        limits: Limits,
        incoming: mpsc::Sender<Queued<Incoming>>,
    ) -> (Self, mpsc::Receiver<Queued<Outbound>>) {
        let (answer_tx, answers) = mpsc::channel(ANSWER_CAPACITY);
        let inbound = Self {
            shared,
            limit: limits.message,
            incoming,
            answers: answer_tx,
            answer_budget: Budget::new(limits.receive_buffer_bytes, false),
        };

        (inbound, answers)
    }

    #[cfg(feature = "websocket")]
    pub async fn receive_text(
        &self,
        text: &str,
        allow_missing_jsonrpc: bool,
    ) -> Result<(), ConnectionError> {
        let message = if allow_missing_jsonrpc {
            self.limit.decode_lenient(text.as_bytes())
        } else {
            self.limit.decode(text.as_bytes())
        };

        self.receive(message.map_err(ConnectionError::Decode)?)
            .await
    }

    pub async fn receive(&self, message: Message) -> Result<(), ConnectionError> {
        let Some(answer) = self.shared.route(message, &self.incoming).await? else {
            return Ok(());
        };

        // An answer over the message limit is not sent, so a refused request stays unanswered.
        // The connection stays open, as it does when `serve` can send no reply to a request.
        let Ok(encoded) = self.limit.encode(&answer) else {
            tracing::debug!(
                target: "kelson_jsonrpc::connection::driver",
                "left out an answer over the message limit"
            );

            return Ok(());
        };

        self.answer_budget
            .try_send(
                &self.answers,
                Outbound::new(encoded, None),
                message_bytes(&answer),
            )
            .map_err(|_| ConnectionError::Overflow)
    }
}
