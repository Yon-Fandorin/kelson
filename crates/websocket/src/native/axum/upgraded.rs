//! Adapts an upgraded hyper connection to a server WebSocket.

use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};

use hyper::upgrade;
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_tungstenite::{WebSocketStream, tungstenite::protocol};

use super::super::{
    config::config,
    connection::Connection,
    socket::{WebSocket, from_connection},
    stream::QueuedStream,
};

/// The stream underlying a [`WebSocket`] accepted by [`WebSocketUpgrade`](crate::WebSocketUpgrade).
#[derive(Debug)]
pub struct Upgraded(TokioIo<upgrade::Upgraded>);

pub async fn from_upgrade(io: upgrade::Upgraded, limit: usize) -> WebSocket<Upgraded> {
    // Keep any bytes that hyper read past the end of the HTTP headers.
    let stream = Upgraded(TokioIo::new(io));
    let role = protocol::Role::Server;
    let socket = WebSocketStream::from_raw_socket(
        QueuedStream::new(stream, role),
        role,
        Some(config(limit)),
    )
    .await;

    from_connection(Connection::new(socket, limit))
}

impl AsyncRead for Upgraded {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl AsyncWrite for Upgraded {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}
