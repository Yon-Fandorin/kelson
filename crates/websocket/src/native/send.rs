use std::task::{Context, Poll, ready};

use futures_util::SinkExt;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::tungstenite::Message as Frame;

use super::{
    failure::sanitize,
    keep_alive::{KeepAlive, Phase, poll_watch},
    stream::Socket,
};
use crate::WebSocketError;

pub fn text_frame(text: String, limit: usize) -> Result<Frame, WebSocketError> {
    if text.len() > limit {
        return Err(WebSocketError::SendTooLarge);
    }

    Ok(Frame::text(text))
}

pub fn poll_flush<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut Socket<S>,
    keep_alive: Option<&mut KeepAlive>,
    cx: &mut Context<'_>,
) -> Poll<Result<(), WebSocketError>> {
    ready!(poll_watch(
        keep_alive,
        socket,
        cx,
        Phase::Open,
        |socket, cx| socket.poll_flush_unpin(cx)
    ))?
    .map_err(sanitize)?;

    Poll::Ready(Ok(()))
}
