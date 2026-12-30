use std::pin::pin;

use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc,
    task::yield_now,
};

use super::{Driver, state::next_outbound};
use crate::{
    ConnectionError,
    connection::close::Close,
    websocket::{WebSocket, WebSocketError},
};

impl Driver {
    pub async fn websocket<S: AsyncRead + AsyncWrite + Unpin>(
        mut self,
        socket: WebSocket<S>,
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
                    yield_now().await;
                }
            };

            let write = async {
                loop {
                    let outbound = tokio::select! {
                        biased;
                        close = closing.recv() => return close.ok_or(ConnectionError::Closed),
                        next = next_outbound(&mut self.outgoing, &mut self.answers, &mut self.unread) =>
                            next.ok_or(ConnectionError::Closed)?,
                    };

                    let (message, completion) = outbound.start(&self.inbound.shared, 0);
                    self.completion = completion;

                    tx.send_text(message).await?;
                    self.completion.complete();
                    yield_now().await;
                }
            };

            // A receive must not cancel a blocked send. Poll the writer first so a
            // completed flush reaches its waiter before we handle the next input.
            let mut read = pin!(read);
            let (code, reason, done) = tokio::select! {
                biased;
                result = write => match result {
                    Err(ConnectionError::WebSocket(error))
                        if !matches!(error, WebSocketError::TimedOut) =>
                    {
                        // Buffered replies can still complete calls. The write error ends the
                        // connection unless routing a reply has already closed it.
                        let _ = read.await;

                        return Err(ConnectionError::WebSocket(error));
                    },
                    result => result?,
                },
                result = &mut read => return result,
            };

            // Release senders waiting for room or a flush before waiting for the peer.
            self.outgoing.close();
            while self.outgoing.try_recv().is_ok() {}

            let result = match tx.close_with(code, &reason).await {
                // The receiver may already be writing the reply to a peer close.
                Err(WebSocketError::Closed) => read.await,
                result => result.map_err(ConnectionError::from),
            };

            let _ = done.send(result);

            Ok(())
        };

        let result = Self::run(&self.inbound.shared, drive).await;
        let code = rx.peer_close_code();
        drop(rx);
        self.finish_socket(result, code, &mut closing);
    }
}
