use std::sync::Arc;

use tokio::sync::{mpsc, oneshot};

use super::{Queued, driver::Outbound, routes::Shared};
use crate::{ConnectionError, Incoming, Message, MessageLimit};

// A subscription keeps a clone of the sending side so it can report why the connection
// closed even after the application drops the connection handle.
#[derive(Clone)]
pub struct Link {
    pub shared: Arc<Shared>,
    pub limit: MessageLimit,
    pub outgoing: mpsc::Sender<Outbound>,
    // The unread requests of each dropped call stream. A stream takes a place in `outgoing` for
    // its own request first, and the unread ones still count against the memory for streams, so
    // this needs no bound of its own.
    pub unread: mpsc::UnboundedSender<Vec<Queued<Incoming>>>,
}

impl Link {
    pub async fn send(&self, message: Message) -> Result<(), ConnectionError> {
        self.shared.check_open()?;
        let encoded = self.limit.encode(&message)?;
        // Only the bytes wait in the queue.
        drop(message);

        let (flushed, mut done) = oneshot::channel();
        self.outgoing
            .send(Outbound::new(encoded, Some(flushed)))
            .await
            .map_err(|_| self.shared.failure())?;

        // A send that reserved room just before the driver closed the queue can
        // land after the driver drained it. Keep any flush that already succeeded.
        if self.outgoing.is_closed() {
            done.close();
        }

        done.await.map_err(|_| self.shared.failure())
    }

    pub fn unsubscribe(&self) {
        self.shared.unsubscribe();
    }

    pub fn failure(&self) -> ConnectionError {
        self.shared.failure()
    }

    pub fn stop_if_open(&self) {
        if self.shared.close(ConnectionError::Closed) {
            self.shared.stop.notify_one();
        }
    }
}
