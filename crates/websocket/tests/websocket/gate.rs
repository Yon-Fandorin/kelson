use std::{
    cell::RefCell,
    io,
    mem::take,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use kelson_websocket::{WebSocket, WebSocketError, tungstenite::protocol};
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf, duplex};
use tokio_tungstenite::{WebSocketStream, accept_async};

use super::support::{request, upgrade_with_limit};

pub type GatedConnection = (
    WebSocket<GatedStream>,
    WebSocketStream<DuplexStream>,
    Rc<RefCell<WriteGate>>,
);

pub async fn gated_connection(
    role: protocol::Role,
    limit: usize,
    pipe_bytes: usize,
) -> Result<GatedConnection, WebSocketError> {
    let (socket, peer) = duplex(pipe_bytes);
    let gate = Rc::new(RefCell::new(WriteGate::default()));
    let socket = GatedStream {
        inner: socket,
        gate: Rc::clone(&gate),
    };
    let (socket, peer) = match role {
        protocol::Role::Server => upgrade_with_limit(socket, peer, limit).await?,
        protocol::Role::Client => {
            let (connected, accepted) = tokio::join!(
                kelson_websocket::Connector::default()
                    .max_message_size(limit)
                    .connect_stream(socket, request()),
                accept_async(peer),
            );

            (connected?, accepted.unwrap())
        },
    };

    Ok((socket, peer, gate))
}

#[derive(Default)]
pub struct WriteGate {
    pub blocked: bool,
    // Bytes that writes can still take. `None` leaves writes unlimited.
    pub allowance: Option<usize>,
    pub flush: FlushGate,
    pub waker: Option<Waker>,
    pub reset_next_write: bool,
    pub reset_write_len: Option<usize>,
    // One-shot flag for the next read that returns data. That read unblocks writes, resets the
    // next write and records writes in an empty `recorded_writes`.
    pub reset_after_read: bool,
    // Each write attempt while this is `Some`.
    pub recorded_writes: Option<Vec<Vec<u8>>>,
}

#[derive(Clone, Copy, Default)]
pub enum FlushGate {
    #[default]
    Open,
    Blocked,
    // Lets one flush through, then blocks.
    BlockedAfterOne,
    // Blocked once the write allowance is used up.
    BlockedWhenSpent,
    Failed(io::ErrorKind),
    ResetOnce,
}

// Applies `change` to the gate and wakes the operation that waits on it.
pub fn update_gate(
    gate: &RefCell<WriteGate>,
    change: impl FnOnce(&mut WriteGate),
) -> io::Result<()> {
    let waker = {
        let mut state = gate.borrow_mut();
        change(&mut state);
        state
            .waker
            .take()
            .ok_or_else(|| io::Error::other("expected a waker for the blocked operation"))?
    };

    waker.wake();

    Ok(())
}

// Lifts every write and flush limit.
pub fn release_writes(gate: &RefCell<WriteGate>) -> io::Result<()> {
    update_gate(gate, |gate| {
        gate.blocked = false;
        gate.allowance = None;
        gate.flush = FlushGate::Open;
    })
}

pub struct GatedStream {
    inner: DuplexStream,
    gate: Rc<RefCell<WriteGate>>,
}

impl AsyncRead for GatedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let filled = buf.filled().len();
        let read = Pin::new(&mut self.inner).poll_read(cx, buf);
        if matches!(read, Poll::Ready(Ok(()))) && buf.filled().len() > filled {
            let mut gate = self.gate.borrow_mut();
            if take(&mut gate.reset_after_read) {
                gate.blocked = false;
                gate.allowance = None;
                gate.reset_next_write = true;
                gate.recorded_writes = Some(Vec::new());
            }
        }

        read
    }
}

impl AsyncWrite for GatedStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let stream = self.get_mut();
        let mut gate = stream.gate.borrow_mut();
        let reset_for_length = gate.reset_write_len == Some(buf.len());
        let stalled = gate.blocked || gate.allowance == Some(0);
        if stalled && !reset_for_length {
            gate.waker = Some(cx.waker().clone());
            return Poll::Pending;
        }

        if !buf.is_empty() {
            if let Some(recorded) = &mut gate.recorded_writes {
                recorded.push(buf.to_vec());
            }

            if reset_for_length {
                gate.reset_write_len = None;
                gate.blocked = false;
            }

            if reset_for_length || take(&mut gate.reset_next_write) {
                return Poll::Ready(Err(io::ErrorKind::ConnectionReset.into()));
            }
        }

        let len = gate
            .allowance
            .map_or(buf.len(), |allowance| allowance.min(buf.len()));
        let written = Pin::new(&mut stream.inner).poll_write(cx, &buf[..len]);
        if let (Some(allowance), Poll::Ready(Ok(bytes))) = (&mut gate.allowance, &written) {
            *allowance -= bytes;
        }

        written
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let stream = self.get_mut();
        let mut gate = stream.gate.borrow_mut();
        let blocked = match gate.flush {
            FlushGate::Open => false,
            FlushGate::Blocked => true,
            FlushGate::BlockedAfterOne => {
                gate.flush = FlushGate::Blocked;

                false
            },
            FlushGate::BlockedWhenSpent => gate.allowance == Some(0),
            FlushGate::Failed(kind) => {
                return Poll::Ready(Err(io::Error::new(kind, InjectedFlushError)));
            },
            FlushGate::ResetOnce => {
                gate.flush = FlushGate::Open;
                return Poll::Ready(Err(io::ErrorKind::ConnectionReset.into()));
            },
        };

        if blocked {
            gate.waker = Some(cx.waker().clone());
            return Poll::Pending;
        }

        Pin::new(&mut stream.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[derive(Debug, thiserror::Error)]
#[error("injected flush failure")]
struct InjectedFlushError;

// Returns whether `error` still carries the injected flush error.
pub fn is_injected_flush_error(error: &WebSocketError) -> bool {
    matches!(error, WebSocketError::Io(error)
        if error.kind() == io::ErrorKind::BrokenPipe
            && error.get_ref().is_some_and(|source| source.is::<InjectedFlushError>()))
}
