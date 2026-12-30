use std::mem;

use tokio::io::{AsyncRead, AsyncWrite};

use super::{keep_alive::KeepAlive, stream::Socket};
use crate::WebSocketError;

// `WebSocket` owns this state until a split, and then the two halves share it.
pub struct Connection<S> {
    // The open socket, or the error that the next call returns. A transport error stays here until
    // one call has returned it, and then `Closed` takes its place.
    pub socket: Result<Socket<S>, WebSocketError>,
    // A pong was handed to `QueuedStream` and the transport has not flushed it yet, even if all
    // of its bytes are written. Nothing replaces that pong, even if none of it is written.
    pub pending_pong: bool,
    // The reply to the latest ping read while `pending_pong` was set. The buffer is empty when no
    // reply is waiting.
    pub next_pong: Vec<u8>,
    pub limit: usize,
    pub peer_close_code: Option<u16>,
    // Set by `keep_alive_timeout`. No timer exists without it.
    pub keep_alive: Option<KeepAlive>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    pub fn new(socket: Socket<S>, limit: usize) -> Self {
        Self {
            socket: Ok(socket),
            pending_pong: false,
            next_pong: Vec::new(),
            limit,
            peer_close_code: None,
            keep_alive: None,
        }
    }

    // Puts the latest reply after the unwritten output and ahead of the next frame.
    pub fn queue_pongs(&mut self) -> Result<(), WebSocketError> {
        let socket = self.socket.as_mut().map_err(take_error)?;
        socket.get_mut().queue(mem::take(&mut self.next_pong));
        self.pending_pong = false;

        Ok(())
    }

    pub fn take_socket(&mut self) -> Result<Socket<S>, WebSocketError> {
        self.queue_pongs()?;

        mem::replace(&mut self.socket, Err(WebSocketError::Closed))
    }

    // Drops the socket and both pongs without writing. The next call returns `reason`.
    pub fn discard(&mut self, reason: WebSocketError) {
        self.socket = Err(reason);
        self.pending_pong = false;
        self.next_pong = Vec::new();
    }
}

// Returns a kept error and leaves `Closed` in its place, so only one call returns it.
pub fn take_error(error: &mut WebSocketError) -> WebSocketError {
    mem::replace(error, WebSocketError::Closed)
}
