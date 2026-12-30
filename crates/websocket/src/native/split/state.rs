use std::{
    mem,
    task::{Context, Poll, ready},
};

use futures_util::SinkExt;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::tungstenite::Message as Frame;

use crate::{
    WebSocketError,
    native::{
        close_reply::CloseReply,
        connection::{Connection, take_error},
        failure::sanitize,
        keep_alive::KeepAlive,
        receive::{Incoming, poll_incoming},
        send::poll_flush,
        stream::Socket,
    },
};

pub struct State<S> {
    ws: Connection<S>,
    sending: bool,
    peer: Peer,
}

enum Peer {
    Reading,
    Closing(CloseReply),
    // Only the receiver can consume the end of input.
    Eof,
    // The receiver found a write failure that belongs to the active send.
    SendFailed,
}

impl<S> State<S> {
    pub fn new(ws: Connection<S>) -> Self {
        Self {
            ws,
            sending: false,
            peer: Peer::Reading,
        }
    }

    pub fn is_closed(&self) -> bool {
        self.ws.socket.is_err()
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> State<S> {
    fn draining(&self) -> bool {
        self.ws
            .socket
            .as_ref()
            .is_ok_and(|socket| socket.get_ref().is_draining())
    }

    pub fn poll_open(&mut self, cx: &mut Context<'_>) -> Poll<Result<usize, WebSocketError>> {
        ready!(self.poll_reply(cx));
        if self.draining() {
            return Poll::Ready(Err(WebSocketError::Closed));
        }

        self.ws.socket.as_mut().map_err(take_error)?;

        Poll::Ready(Ok(self.ws.limit))
    }

    pub fn poll_send(
        &mut self,
        cx: &mut Context<'_>,
        frame: &mut Option<Frame>,
    ) -> Poll<Result<(), WebSocketError>> {
        // A close can arrive while we encode the message or wait for a write.
        ready!(self.poll_open(cx))?;
        if !self.sending {
            self.ws.queue_pongs()?;
            self.sending = true;
        }

        let ws = &mut self.ws;
        let socket = ws.socket.as_mut().map_err(take_error)?;
        if frame.is_some() {
            ready!(socket.poll_ready_unpin(cx)).map_err(sanitize)?;
            if let Some(outgoing) = frame.take() {
                socket.start_send_unpin(outgoing).map_err(sanitize)?;
            }
        }

        ready!(poll_flush(socket, ws.keep_alive.as_mut(), cx))?;
        ws.pending_pong = false;
        if !ws.next_pong.is_empty() {
            // A stream of pings must not extend this send beyond the first reply.
            socket.get_mut().queue(mem::take(&mut ws.next_pong));
            ws.pending_pong = socket.poll_flush_unpin(cx).map_err(sanitize)?.is_pending();
        }

        Poll::Ready(Ok(()))
    }

    pub fn poll_recv(
        &mut self,
        cx: &mut Context<'_>,
        peer_close_code: &mut Option<u16>,
    ) -> Poll<Result<Incoming, WebSocketError>> {
        if matches!(self.peer, Peer::Reading) {
            match ready!(poll_incoming(&mut self.ws, cx, self.sending))? {
                Incoming::Close(code) => {
                    // The sender can finish the reply before the receiver polls again.
                    *peer_close_code = code;
                    if self.draining() {
                        // The send already failed, so we cannot reply to the close.
                        self.ws.discard(WebSocketError::Closed);

                        return Poll::Ready(Err(WebSocketError::Closed));
                    }

                    self.ws.queue_pongs()?;
                    self.peer = Peer::Closing(CloseReply::WebSocket);
                },
                incoming => return Poll::Ready(Ok(incoming)),
            }
        }

        ready!(self.poll_reply(cx));

        match self.peer {
            Peer::Eof => {
                self.peer = Peer::Reading;

                Poll::Ready(Ok(Incoming::Close(*peer_close_code)))
            },
            Peer::SendFailed if self.sending => Poll::Pending,
            _ => Poll::Ready(Err(match &mut self.ws.socket {
                Err(error) => take_error(error),
                Ok(_) => WebSocketError::Closed,
            })),
        }
    }

    // Either task may complete the reply. Store its result before waking the other task.
    fn poll_reply(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        if let Peer::Closing(reply) = &mut self.peer
            && let Ok(socket) = &mut self.ws.socket
        {
            let result = ready!(reply.poll(socket, self.ws.keep_alive.as_mut(), cx));
            self.peer = match &result {
                Ok(()) => Peer::Eof,
                Err(_) if self.sending => Peer::SendFailed,
                Err(_) => Peer::Reading,
            };

            self.ws
                .discard(result.err().unwrap_or(WebSocketError::Closed));
        }

        Poll::Ready(())
    }

    // A local close cannot take the socket while the receiver is replying or draining input.
    pub fn take(&mut self) -> Result<(Socket<S>, Option<KeepAlive>), WebSocketError> {
        if matches!(self.peer, Peer::Closing(_)) || self.draining() {
            return Err(WebSocketError::Closed);
        }

        Ok((self.ws.take_socket()?, self.ws.keep_alive.take()))
    }

    // A write error leaves the input buffer for the receiver. A timeout ends both halves.
    pub fn finish_send(&mut self, error: Option<&WebSocketError>) -> bool {
        let started = mem::take(&mut self.sending);
        if started
            && let Some(error) = error
            && let Ok(socket) = &mut self.ws.socket
        {
            if !matches!(error, WebSocketError::TimedOut) {
                socket.get_mut().drain();
            } else {
                self.ws.discard(WebSocketError::Closed);
            }
        }

        started
    }

    // Cancelling a send ends the connection only after I/O has started.
    pub fn cancel_send(&mut self) -> bool {
        if !mem::take(&mut self.sending) {
            return false;
        }

        self.abort();

        true
    }

    // Cancelling a receive ends the connection only during a close reply.
    pub fn cancel_receive(&mut self) -> bool {
        if !matches!(self.peer, Peer::Closing(_)) {
            return false;
        }

        self.abort();

        true
    }

    fn abort(&mut self) {
        // A failed close reply may already have left an error for the cancelled send.
        if self.ws.socket.is_ok() {
            self.peer = Peer::Reading;
            self.ws.discard(WebSocketError::Closed);
        }
    }
}
