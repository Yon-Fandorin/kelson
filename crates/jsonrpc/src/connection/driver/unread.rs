//! Answers requests left unread in dropped call streams.

use std::vec;

use kelson_error::Kind;
use tokio::sync::mpsc;

use super::outbound::Outbound;
use crate::{
    Incoming, MessageLimit,
    connection::{Queued, answers::refusal},
};

// The requests that the application left unread in the call streams that it dropped. They keep
// their share of the memory for streams until they are answered.
pub struct Unread {
    limit: MessageLimit,
    dropped: mpsc::UnboundedReceiver<Vec<Queued<Incoming>>>,
    current: vec::IntoIter<Queued<Incoming>>,
}

impl Unread {
    pub fn new(
        limit: MessageLimit,
        dropped: mpsc::UnboundedReceiver<Vec<Queued<Incoming>>>,
    ) -> Self {
        Self {
            limit,
            dropped,
            current: Vec::new().into_iter(),
        }
    }

    // Returns the answer to the next unread request, or `None` once no stream can be dropped any
    // more. Cancelling this future loses nothing.
    pub async fn next_answer(&mut self) -> Option<Outbound> {
        loop {
            for message in &mut self.current {
                let Incoming::Request { id, .. } = message.into_item() else {
                    continue;
                };

                match self.limit.encode(&refusal(id, Kind::Cancelled)) {
                    Ok(answer) => return Some(Outbound::new(answer, None)),
                    Err(_) => {
                        tracing::debug!(
                            target: "kelson_jsonrpc::connection::driver",
                            "left out an answer over the message limit"
                        );
                    },
                }
            }

            self.current = self.dropped.recv().await?.into_iter();
        }
    }
}
