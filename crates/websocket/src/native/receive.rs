use std::{
    future::poll_fn,
    mem,
    task::{Context, Poll, ready},
};

use futures_util::{FutureExt, SinkExt, StreamExt};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    task::{coop::unconstrained, yield_now},
};
use tokio_tungstenite::tungstenite::{
    Error as TransportError, Message as Frame, Utf8Bytes, error::ProtocolError,
};

use super::{
    close_on_error::try_close_on_error,
    connection::{Connection, take_error},
    failure::sanitize,
    keep_alive::{Phase, poll_watch},
    stream::{Socket, append_queued, take_queued},
};
use crate::WebSocketError;

pub enum Incoming {
    Text(Utf8Bytes),
    Control,
    Close(Option<u16>),
}

// Copies the complete text and yields between control frames, both outside the shared lock.
pub async fn receive(
    mut poll: impl FnMut(&mut Context<'_>) -> Poll<Result<Incoming, WebSocketError>>,
) -> Result<Option<String>, WebSocketError> {
    loop {
        match poll_fn(&mut poll).await? {
            Incoming::Text(bytes) => return Ok(Some(bytes.to_string())),
            Incoming::Control => yield_now().await,
            Incoming::Close(_) => return Ok(None),
        }
    }
}

// Polls one frame. A close leaves the automatic reply for the caller to flush.
pub fn poll_incoming<S: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut Connection<S>,
    cx: &mut Context<'_>,
    sending: bool,
) -> Poll<Result<Incoming, WebSocketError>> {
    let frame = match ready!(poll_frame(ws, cx, sending)) {
        Ok(frame) => frame,
        Err(error) => {
            ws.discard(WebSocketError::Closed);

            return Poll::Ready(Err(error));
        },
    };

    match frame {
        Frame::Text(bytes) => return Poll::Ready(Ok(Incoming::Text(bytes))),
        Frame::Binary(_) => return Poll::Ready(Err(WebSocketError::Binary)),
        Frame::Close(frame) => {
            let code = frame.map(|close| u16::from(close.code));
            ws.peer_close_code = code;

            return Poll::Ready(Ok(Incoming::Close(code)));
        },
        Frame::Ping(_) => {
            let socket = ws.socket.as_mut().map_err(take_error)?;
            let collected = if ws.pending_pong {
                take_queued(socket, cx).map(|pong| ws.next_pong = pong)
            } else {
                append_queued(socket, cx).map(|()| ws.pending_pong = true)
            };

            if let Err(error) = collected {
                ws.discard(WebSocketError::Closed);

                return Poll::Ready(Err(error));
            }
        },
        Frame::Pong(_) | Frame::Frame(_) => {},
    }

    Poll::Ready(Ok(Incoming::Control))
}

fn poll_frame<S: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut Connection<S>,
    cx: &mut Context<'_>,
    sending: bool,
) -> Poll<Result<Frame, WebSocketError>> {
    let socket = ws.socket.as_mut().map_err(take_error)?;
    if socket.get_ref().is_draining() {
        // A failed write leaves only complete data and control frames. Never wait for more
        // bytes or attempt a protocol close on this stream. This read is the last chance to get
        // bytes that have arrived, so it runs even when the task has used up its Tokio budget.
        return match unconstrained(socket.next()).poll_unpin(cx) {
            Poll::Ready(Some(Ok(frame))) => Poll::Ready(Ok(frame)),
            _ => Poll::Ready(Err(WebSocketError::Closed)),
        };
    }

    let mut failure = None;
    let frame = if sending {
        // The sender owns the flush and timer, but reads still restart the silence.
        let input = socket.poll_next_unpin(cx);
        if let Some(keep) = &mut ws.keep_alive
            && socket.get_mut().take_restart()
        {
            keep.restart();
        }

        ready!(input)
    } else {
        ready!(poll_watch(
            ws.keep_alive.as_mut(),
            socket,
            cx,
            Phase::Open,
            |socket, cx| {
                if let Poll::Ready(Err(error)) =
                    poll_pongs(socket, cx, &mut ws.pending_pong, &mut ws.next_pong)
                {
                    failure = Some(error);
                }

                if failure.is_none() {
                    return socket.poll_next_unpin(cx);
                }

                // The error ends the connection, so this read is also the last chance.
                match unconstrained(socket.next()).poll_unpin(cx) {
                    Poll::Pending => Poll::Ready(None),
                    input => input,
                }
            }
        ))?
    };

    // Deliver a complete message or record the close code before reporting the pong failure.
    if let Some(error) = failure {
        if !matches!(
            frame,
            Some(Ok(Frame::Text(_) | Frame::Binary(_) | Frame::Close(_)))
        ) {
            return Poll::Ready(Err(sanitize(error)));
        }

        ws.discard(sanitize(error));
    }

    let frame = frame.ok_or(WebSocketError::Protocol(
        ProtocolError::ResetWithoutClosingHandshake,
    ))?;
    let frame = frame
        .inspect_err(|error| try_close_on_error(ws, error))
        .map_err(sanitize)?;

    Poll::Ready(Ok(frame))
}

fn poll_pongs<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    cx: &mut Context<'_>,
    pending: &mut bool,
    next: &mut Vec<u8>,
) -> Poll<Result<(), TransportError>> {
    while *pending || socket.get_ref().pending_ping() {
        ready!(socket.poll_flush_unpin(cx))?;

        if next.is_empty() {
            *pending = false;
        } else {
            // Poll the promoted reply now so the transport registers a blocked writer.
            socket.get_mut().queue(mem::take(next));
        }
    }

    Poll::Ready(Ok(()))
}
