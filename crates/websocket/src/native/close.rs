use std::future::poll_fn;

use futures_util::{SinkExt, StreamExt};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    task,
};
use tokio_tungstenite::tungstenite::{
    Message as Frame,
    protocol::{CloseFrame, frame::coding::CloseCode},
};

use super::{
    failure::sanitize,
    keep_alive::{KeepAlive, Phase, poll_watch},
    stream::Socket,
};
use crate::{WebSocketError, close_reason::close_reason};

pub async fn close<S: AsyncRead + AsyncWrite + Unpin>(
    mut socket: Socket<S>,
    mut keep_alive: Option<KeepAlive>,
    status: Option<(u16, &str)>,
) -> Result<(), WebSocketError> {
    let frame = status
        .map(|(code, reason)| close_frame(code, reason))
        .transpose()?;
    // Writing a close frame also flushes it. If that blocked, `poll_ready` finishes the flush.
    // Do not flush again otherwise, because the peer may already have replied.
    socket.feed(Frame::Close(frame)).await.map_err(sanitize)?;

    poll_fn(|cx| {
        poll_watch(
            keep_alive.as_mut(),
            &mut socket,
            cx,
            Phase::Closing,
            |socket, cx| socket.poll_ready_unpin(cx),
        )
    })
    .await?
    .map_err(sanitize)?;

    while let Some(frame) = poll_fn(|cx| {
        poll_watch(
            keep_alive.as_mut(),
            &mut socket,
            cx,
            Phase::Closing,
            |socket, cx| socket.poll_next_unpin(cx),
        )
    })
    .await?
    {
        if matches!(frame.map_err(sanitize)?, Frame::Close(_)) {
            break;
        }

        task::yield_now().await;
    }

    Ok(())
}

fn close_frame(code: u16, reason: &str) -> Result<CloseFrame, WebSocketError> {
    let code = CloseCode::from(code);
    if !code.is_allowed() {
        return Err(WebSocketError::InvalidCloseCode(code.into()));
    }

    Ok(CloseFrame {
        code,
        reason: close_reason(reason).into(),
    })
}
