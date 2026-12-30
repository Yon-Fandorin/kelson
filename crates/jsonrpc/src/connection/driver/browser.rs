use std::{future::poll_fn, mem, pin::pin, task::Poll};

use tokio::sync::mpsc;

use super::{Driver, state::next_outbound};
use crate::{ConnectionError, connection::close::Close, websocket::WebSocket};

impl Driver {
    pub async fn browser(
        mut self,
        socket: WebSocket,
        allow_missing_jsonrpc: bool,
        mut closing: mpsc::Receiver<Close>,
    ) {
        let (mut tx, mut rx) = socket.split();
        let drive = async {
            let read = async {
                loop {
                    let text = rx.recv_text().await?.ok_or(ConnectionError::Closed)?;
                    self.inbound
                        .receive_text(&text, allow_missing_jsonrpc)
                        .await?;
                    // Let a waiting consumer drain a burst that the socket has queued.
                    yield_once().await;
                }
            };

            let write = async {
                loop {
                    let outbound = tokio::select! {
                        biased;
                        close = closing.recv() => return close.ok_or(ConnectionError::Closed).map(Some),
                        next = next_outbound(&mut self.outgoing, &mut self.answers, &mut self.unread) =>
                            next.ok_or(ConnectionError::Closed)?,
                    };

                    let (message, completion) =
                        outbound.start(&self.inbound.shared, tx.queued_messages());
                    self.completion = completion;

                    // A send fails only once the connection is ending.
                    if tx.send_text(message).await.is_err() {
                        return Ok(None);
                    }

                    self.completion.complete();
                }
            };

            let mut read = pin!(read);

            let close = tokio::select! {
                biased;
                result = &mut read => return result,
                result = write => result?,
            };

            let Some((code, reason, done)) = close else {
                // The read reports why the send failed, after the messages that had arrived.
                return read.await;
            };

            // Release senders waiting for room or a flush before waiting for the peer.
            self.outgoing.close();
            while self.outgoing.try_recv().is_ok() {}

            let result = tx
                .close_with(code, &reason)
                .await
                .map_err(ConnectionError::from);
            let _ = done.send(result);

            Ok(())
        };

        let result = Self::run(&self.inbound.shared, drive).await;
        let peer_close_code = rx.peer_close_code();
        drop(rx);
        self.finish_socket(result, peer_close_code, &mut closing);
    }
}

// Lets other tasks run once, as `tokio::task::yield_now` does, which needs the `rt` feature that a
// browser build leaves out.
async fn yield_once() {
    let mut yielded = false;

    poll_fn(|cx| {
        if mem::replace(&mut yielded, true) {
            return Poll::Ready(());
        }

        cx.waker().wake_by_ref();

        Poll::Pending
    })
    .await;
}
