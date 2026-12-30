use std::{
    io, mem,
    pin::Pin,
    task::{Context, Poll},
};

use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    task::coop::has_budget_remaining,
};

// Largest part that a paced write hands to the transport before it flushes. A transport with a
// buffer of its own, such as a TLS stream, then shows how the output leaves that buffer.
const PART_BYTES: usize = 16 * 1024;

// The caller's stream and what its reads and writes have shown. It records a connection reset and
// when a new silence is due, and fails a nonempty write without progress, because tungstenite's
// handshake panics on one.
pub struct Transport<S> {
    inner: S,
    write_reset: bool,
    // Writes go out in parts, each flushed before the next.
    paced: bool,
    // A part failed after earlier parts had already been accepted.
    write_error: Option<io::Error>,
    // The latest write, or the latest flush, found no room.
    write_blocked: bool,
    flush_blocked: bool,
    // Whether a new silence is due since `take_restart`: bytes arrived, output went out that had
    // found no room, or output began to wait for room.
    restart: bool,
}

impl<S> Transport<S> {
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            write_reset: false,
            paced: false,
            write_error: None,
            write_blocked: false,
            flush_blocked: false,
            restart: false,
        }
    }

    // Makes later writes show their progress as finely as they can, for a keep-alive.
    pub fn pace(&mut self) {
        self.restart = false;
        self.paced = true;
    }

    // Returns whether a write or flush met a connection reset.
    pub fn was_reset(&self) -> bool {
        self.write_reset
    }

    // Returns whether a new silence is due since the last call.
    pub fn take_restart(&mut self) -> bool {
        mem::take(&mut self.restart)
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Transport<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let filled = buf.filled().len();
        let read = Pin::new(&mut self.inner).poll_read(cx, buf);
        if buf.filled().len() > filled {
            self.restart = true;
        }

        read
    }
}

impl<S: AsyncWrite + Unpin> Transport<S> {
    // Writes from `buf`. A paced write takes as many parts as the stream has room for.
    pub fn poll_write(&mut self, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        if let Some(error) = self.write_error.take() {
            return Poll::Ready(Err(error));
        }

        if !self.paced {
            return self.poll_part(cx, buf);
        }

        let mut written = 0;
        while written < buf.len() {
            // The stream passes the earlier part on before it gets the next one.
            let part = match self.poll_flush(cx) {
                Poll::Ready(Ok(())) => {
                    let end = buf.len().min(written + PART_BYTES);

                    self.poll_part(cx, &buf[written..end])
                },
                Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
                Poll::Pending => Poll::Pending,
            };

            match part {
                Poll::Ready(Ok(count)) => written += count,
                Poll::Ready(Err(error)) if written == 0 => return Poll::Ready(Err(error)),
                // Report the accepted prefix first. The next write must see even a one-shot error.
                Poll::Ready(Err(error)) => {
                    self.write_error = Some(error);
                    break;
                },
                Poll::Pending => break,
            }
        }

        if written == 0 && !buf.is_empty() {
            Poll::Pending
        } else {
            Poll::Ready(Ok(written))
        }
    }

    pub fn poll_flush(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let flushed = Pin::new(&mut self.inner).poll_flush(cx);
        match &flushed {
            Poll::Ready(Ok(())) => self.restart |= mem::take(&mut self.flush_blocked),
            Poll::Ready(Err(error)) => {
                self.write_reset |= error.kind() == io::ErrorKind::ConnectionReset;
            },
            Poll::Pending => note_refusal(&mut self.flush_blocked, &mut self.restart),
        }

        flushed
    }

    pub fn poll_shutdown(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }

    fn poll_part(&mut self, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        match Pin::new(&mut self.inner).poll_write(cx, buf) {
            Poll::Ready(Ok(0)) if !buf.is_empty() => {
                Poll::Ready(Err(io::ErrorKind::WriteZero.into()))
            },
            Poll::Ready(Ok(written)) => {
                // Only output that follows a refusal shows that earlier output left this side. A
                // stream accepts the first bytes even if the peer is gone.
                self.restart |= mem::take(&mut self.write_blocked);

                Poll::Ready(Ok(written))
            },
            Poll::Ready(Err(error)) => {
                self.write_reset |= error.kind() == io::ErrorKind::ConnectionReset;

                Poll::Ready(Err(error))
            },
            Poll::Pending => {
                note_refusal(&mut self.write_blocked, &mut self.restart);

                Poll::Pending
            },
        }
    }
}

// Records in `blocked` that the stream had no room for a write or a flush. Output that begins to
// wait also starts a new silence, or it would have only what the quiet before it left of the
// limit. Tokio also refuses a task that used up its budget, which says nothing about the stream.
fn note_refusal(blocked: &mut bool, restart: &mut bool) {
    if has_budget_remaining() {
        *restart |= !mem::replace(blocked, true);
    }
}

#[cfg(test)]
mod tests;
