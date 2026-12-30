use std::{
    io, mem,
    pin::Pin,
    task::{Context, Poll, ready},
};

use futures_util::SinkExt;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Error as TransportError, Message as Frame, protocol::Role},
};

use super::{failure::sanitize, transport::Transport};
use crate::WebSocketError;

pub type Socket<S> = WebSocketStream<QueuedStream<S>>;

// A failed send leaves at most one ready transport read for the receiver. A peer that
// keeps writing cannot postpone the end of the connection by filling the buffer again.
enum Input {
    Open,
    LastRead,
    Buffered,
}

// Transport that keeps the output taken from tungstenite. Reads and writes go to the caller's
// stream through `Transport`.
pub struct QueuedStream<S> {
    transport: Transport<S>,
    pub role: Role,
    input: Input,
    // Output taken from tungstenite. Its unwritten part goes out before any new bytes.
    unsent: Vec<u8>,
    // Number of bytes of `unsent` that the transport has accepted.
    sent: usize,
    // A keep-alive ping is waiting for a transport flush.
    pending_ping: bool,
    // Collects writes in memory while `collect_queued` drains tungstenite.
    taken: Option<Vec<u8>>,
}

impl<S> QueuedStream<S> {
    pub fn new(stream: S, role: Role) -> Self {
        Self {
            transport: Transport::new(stream),
            role,
            input: Input::Open,
            unsent: Vec::new(),
            sent: 0,
            pending_ping: false,
            taken: None,
        }
    }

    pub fn drain(&mut self) {
        self.input = Input::LastRead;
    }

    pub fn is_draining(&self) -> bool {
        !matches!(self.input, Input::Open)
    }

    pub fn pending_ping(&self) -> bool {
        self.pending_ping
    }

    // Appends output behind any bytes that are still unsent.
    pub fn queue(&mut self, bytes: Vec<u8>) {
        if self.unsent.is_empty() {
            self.unsent = bytes;
        } else {
            self.unsent.extend(bytes);
        }
    }

    // Makes later writes show their progress as finely as they can, for a keep-alive.
    pub fn pace(&mut self) {
        self.transport.pace();
    }

    // Returns whether a write or flush met a connection reset.
    pub fn was_reset(&self) -> bool {
        self.transport.was_reset()
    }

    // Returns whether a new silence is due since the last call.
    pub fn take_restart(&mut self) -> bool {
        self.transport.take_restart()
    }
}

impl<S: AsyncWrite + Unpin> QueuedStream<S> {
    // Writes the rest of the queued output, then releases its memory.
    fn poll_unsent(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.sent < self.unsent.len() {
            let rest = &self.unsent[self.sent..];
            let written = ready!(self.transport.poll_write(cx, rest))?;
            self.sent += written;
        }

        self.unsent = Vec::new();
        self.sent = 0;

        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for QueuedStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.input {
            Input::Open => {},
            Input::LastRead => self.input = Input::Buffered,
            Input::Buffered => return Poll::Ready(Ok(())),
        }

        Pin::new(&mut self.transport).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for QueuedStream<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let stream = self.get_mut();
        if let Some(taken) = &mut stream.taken {
            taken.extend_from_slice(buf);
            return Poll::Ready(Ok(buf.len()));
        }

        ready!(stream.poll_unsent(cx))?;

        stream.transport.poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let stream = self.get_mut();
        if stream.taken.is_some() {
            return Poll::Ready(Ok(()));
        }

        ready!(stream.poll_unsent(cx))?;
        ready!(stream.transport.poll_flush(cx))?;
        stream.pending_ping = false;

        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let stream = self.get_mut();
        ready!(stream.poll_unsent(cx))?;

        stream.transport.poll_shutdown(cx)
    }
}

// Takes just the latest automatic pong. No application data remains in tungstenite once
// the first pong has joined the send.
pub fn take_queued<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    cx: &mut Context<'_>,
) -> Result<Vec<u8>, WebSocketError> {
    socket.get_mut().taken = Some(Vec::new());

    collect_queued(socket, cx)
}

// The accepted prefix stays in place, so a partial write resumes at the same offset.
pub fn append_queued<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    cx: &mut Context<'_>,
) -> Result<(), WebSocketError> {
    let stream = socket.get_mut();
    stream.taken = Some(mem::take(&mut stream.unsent));
    socket.get_mut().unsent = collect_queued(socket, cx)?;

    Ok(())
}

// A ping stays behind all earlier bytes, even when later pongs replace one another.
pub fn queue_ping<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    cx: &mut Context<'_>,
) -> Result<(), WebSocketError> {
    let stream = socket.get_mut();
    stream.taken = Some(mem::take(&mut stream.unsent));
    socket
        .start_send_unpin(Frame::Ping(Default::default()))
        .map_err(sanitize)?;
    socket.get_mut().pending_ping = true;
    socket.get_mut().unsent = collect_queued(socket, cx)?;

    Ok(())
}

fn collect_queued<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    cx: &mut Context<'_>,
) -> Result<Vec<u8>, WebSocketError> {
    // Both write and flush complete in memory while `taken` is set.
    let flushed = socket.poll_flush_unpin(cx);
    let taken = socket.get_mut().taken.take().unwrap_or_default();

    match flushed {
        Poll::Ready(result) => result.map(|()| taken).map_err(sanitize),
        Poll::Pending => Err(sanitize(TransportError::Io(
            io::ErrorKind::WouldBlock.into(),
        ))),
    }
}
