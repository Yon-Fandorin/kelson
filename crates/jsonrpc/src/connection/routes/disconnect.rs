//! Records the first reason for closing and wakes callers waiting for it.

use std::mem;

use super::shared::Shared;
use crate::ConnectionError;

/// The first reason a connection ended, returned by
/// [`Connection::on_disconnect`](crate::Connection::on_disconnect).
#[derive(Clone, Debug)]
pub struct Disconnect {
    error: ConnectionError,
    peer_close_code: Option<u16>,
}

impl Disconnect {
    /// Returns the error that [`Connection::recv`](crate::Connection::recv) reports after queued
    /// messages.
    #[must_use]
    pub fn error(&self) -> &ConnectionError {
        &self.error
    }

    /// Returns the code from the peer's WebSocket close frame, if present.
    /// Returns `None` for NDJSON and when the local side closed the connection first.
    #[must_use]
    pub fn peer_close_code(&self) -> Option<u16> {
        self.peer_close_code
    }
}

impl Shared {
    // Returns true only to the caller that first closed the connection.
    pub fn close(&self, error: ConnectionError) -> bool {
        self.close_with_code(error, None)
    }

    pub fn close_with_code(&self, error: ConnectionError, peer_close_code: Option<u16>) -> bool {
        let (pending, events) = {
            let mut routes = self.routes();
            // A later I/O error can run user code on drop. Leave it in the
            // parameter so the lock guard drops first.
            if routes.closed.is_some() {
                return false;
            }

            routes.closed = Some(Disconnect {
                error,
                peer_close_code,
            });

            (mem::take(&mut routes.pending), routes.events.take())
        };

        drop((pending, events));
        self.disconnected.notify_waiters();

        true
    }

    pub fn failure(&self) -> ConnectionError {
        self.routes()
            .closed
            .as_ref()
            .map_or(ConnectionError::Closed, |end| end.error.clone())
    }

    pub async fn on_disconnect(&self) -> Disconnect {
        loop {
            // Subscribe before checking so a close between the check and the await wakes us.
            let notified = self.disconnected.notified();
            if let Some(end) = self.routes().closed.clone() {
                return end;
            }

            notified.await;
        }
    }
}
