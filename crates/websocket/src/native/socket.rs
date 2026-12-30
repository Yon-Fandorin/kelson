use std::{fmt, future::poll_fn, time::Duration};

use futures_util::SinkExt;
#[cfg(feature = "json")]
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::tungstenite::Message as Frame;

use super::{
    close::close,
    close_reply::CloseReply,
    connection::{Connection, take_error},
    failure::sanitize,
    handshake,
    keep_alive::KeepAlive,
    receive::{poll_incoming, receive},
    send::{poll_flush, text_frame},
    split::{self, WebSocketReceiver, WebSocketSender},
};
#[cfg(feature = "json")]
use crate::json;
use crate::{MAX_MESSAGE_SIZE, Origin, WebSocketError, message};

/// A WebSocket that sends and receives complete text messages.
///
/// Use [`Self::close`] to close without a status code or [`Self::close_with`] to
/// tell the peer why. Both wait for a reply. After [`Self::split`], the sender
/// owns these operations.
///
/// When [`Self::recv_text`] detects a protocol violation, invalid UTF-8 or an oversized
/// frame or message, it tries to send close code 1002, 1007 or 1009 respectively.
/// It returns the original transport error without waiting for the peer. A
/// blocked write or a connection reset can prevent the peer from seeing the code.
///
/// Set `tungstenite` to `INFO` or `WARN` because `DEBUG` can log close reasons
/// and `TRACE` can log upgrade headers and message contents.
///
/// This local echo server accepts one connection. Use
/// `kelson-websocket` and `macros`, `rt`, `net` and `time` on Tokio. Pass the
/// browser page's origin as the first argument, for example
/// `http://127.0.0.1:8000`. Connect to the printed address from that page.
///
/// ```no_run
/// use std::time::Duration;
///
/// use kelson_websocket::{Origin, WebSocket};
/// use tokio::{net::TcpListener, time::timeout};
///
/// #[tokio::main(flavor = "current_thread")]
/// async fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let origin: Origin = std::env::args().nth(1).ok_or("missing page origin")?.parse()?;
///     let listener = TcpListener::bind("127.0.0.1:0").await?;
///     println!("ws://{}/", listener.local_addr()?);
///     let (stream, _) = listener.accept().await?;
///     // Send small messages without waiting for the client's acknowledgment.
///     stream.set_nodelay(true)?;
///
///     let limit = Duration::from_secs(30);
///     let mut socket = timeout(limit, WebSocket::accept(stream, &[origin])).await??;
///     while let Some(message) = timeout(limit, socket.recv_text()).await?? {
///         timeout(limit, socket.send_text(message)).await??;
///     }
///
///     Ok(())
/// }
/// ```
pub struct WebSocket<S>(Connection<S>);

// Wraps a finished client or axum upgrade.
pub fn from_connection<S>(connection: Connection<S>) -> WebSocket<S> {
    WebSocket(connection)
}

impl<S: AsyncRead + AsyncWrite + Unpin> WebSocket<S> {
    /// Upgrades a dedicated stream, refusing web pages from other origins.
    ///
    /// A browser names the origin of the page in an Origin header on every
    /// upgrade. Pass the origins to allow as [`Origin`] values, parsed from text
    /// such as `https://app.example.org`. A request is refused if its Origin is
    /// not one of them, is `null` or appears more than once, or if its URL has a
    /// query. An empty list refuses every web page.
    ///
    /// A request without an Origin header does not come from a web page and is
    /// accepted. Other clients can send any Origin or none, so authenticate the
    /// peer separately before granting access to handlers. The caller provides
    /// TLS where needed and sets handshake deadlines.
    ///
    /// The caller also configures the connection under `stream`. On TCP, set
    /// `TCP_NODELAY` before the upgrade, or a small message can wait tens of
    /// milliseconds until the client acknowledges the one before it.
    /// [The example on `WebSocket`](WebSocket) calls Tokio's
    /// `TcpStream::set_nodelay`.
    ///
    /// # Errors
    ///
    /// Returns [`WebSocketError::Refused`] with HTTP 403 if the origin or
    /// request target is rejected. Other upgrade failures return a handshake,
    /// protocol or I/O error.
    pub async fn accept(stream: S, allowed_origins: &[Origin]) -> Result<Self, WebSocketError> {
        Self::accept_with_limit(stream, allowed_origins, MAX_MESSAGE_SIZE).await
    }

    /// Upgrades like [`Self::accept`], limiting messages in both directions
    /// to `bytes` UTF-8 bytes. Give the client the same limit.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::accept`].
    pub async fn accept_with_limit(
        stream: S,
        allowed_origins: &[Origin],
        bytes: usize,
    ) -> Result<Self, WebSocketError> {
        handshake::accept(stream, allowed_origins, message::limit(bytes))
            .await
            .map(Self)
    }

    /// Returns the limit in UTF-8 bytes for each message in either direction.
    /// Values above `isize::MAX as usize - 128 * 1024` are capped at that size.
    #[must_use]
    pub fn message_limit(&self) -> usize {
        self.0.limit
    }

    /// Returns the code in the peer's close frame, if one has been read and has a code.
    #[must_use]
    pub fn peer_close_code(&self) -> Option<u16> {
        self.0.peer_close_code
    }

    /// Ends the connection when no byte moves for `limit`, and pings the peer
    /// after half of it.
    ///
    /// With 30 seconds, for example, a silent peer is pinged after 15, and the
    /// connection ends after 30 with [`WebSocketError::TimedOut`]. Keep-alive
    /// is off by default. Without it, a receive can wait forever after a silent
    /// disconnect.
    ///
    /// Choose a limit longer than both of these:
    ///
    /// - The slowest request of the peer. A peer answers a ping only while it reads, so one that
    ///   handles a request before it reads the next looks silent meanwhile.
    /// - The time that your largest message needs on your slowest link. Bytes that arrive count,
    ///   and so do bytes that the stream takes after it had no room. Bytes that the stream, the
    ///   operating system or the network already holds leave uncounted, and a ping waits behind
    ///   them. A Linux socket can hold a few MiB. Setting `TCP_NOTSENT_LOWAT` before the upgrade
    ///   reduces unsent output. On Linux and Android,
    ///   [`Connector::connect`](crate::Connector::connect) tries to set it only if you first call
    ///   [`Connector::keep_alive_timeout`](crate::Connector::keep_alive_timeout).
    ///
    /// Also note:
    ///
    /// - The timer runs when you poll a receive, send or close. If the first ping is overdue, the
    ///   peer still gets half of `limit` to answer it. If you poll at least one second past the
    ///   reply deadline, the peer gets one more ping and the same wait, once per silence. During a
    ///   close handshake the timer still runs, but the connection sends no more pings.
    /// - An unsplit send reads nothing and can time out while the peer is still sending. After
    ///   [`Self::split`], both halves share this timer. Keep polling the receiver so that incoming
    ///   bytes count even during a blocked send.
    /// - Output that begins to wait for room also starts the silence again, so a connection with
    ///   output on its way can end later, by up to about `limit`.
    /// - A limit of zero ends the connection as soon as it has to wait. Limits over 30 years are
    ///   capped at 30 years.
    ///
    /// # Panics
    ///
    /// Panics outside a Tokio runtime with its time driver enabled.
    #[must_use]
    pub fn keep_alive_timeout(mut self, limit: Duration) -> Self {
        if let Ok(socket) = &mut self.0.socket {
            socket.get_mut().pace();
        }

        self.0.keep_alive = Some(KeepAlive::new(limit));

        self
    }

    /// Reads the next text message as a JSON value of the requested type.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::recv_text`] or [`WebSocketError::Decode`]
    /// for a type or syntax error. A decode error consumes only that message.
    #[cfg(feature = "json")]
    pub async fn recv_json<T: DeserializeOwned>(&mut self) -> Result<Option<T>, WebSocketError> {
        json::decode(self.recv_text().await?)
    }

    /// Reads a text message, handling ping, pong and close frames internally.
    /// A peer close returns `None` after flushing the reply. Further calls fail.
    /// Cancelling while waiting for data preserves the incoming message.
    ///
    /// Pongs are written while this keeps reading. While one pong is blocked,
    /// only the reply to the most recent ping waits behind it. The next I/O on
    /// this connection continues writing both, even after a cancellation.
    ///
    /// # Errors
    ///
    /// A binary message error consumes just that message. A transport
    /// error, including an incoming message over the message limit, ends
    /// the connection. A connection that ends without a close frame returns a
    /// transport error. Cancelling the close reply also ends the connection.
    /// With [`Self::keep_alive_timeout`], a silent peer ends it with
    /// [`WebSocketError::TimedOut`].
    ///
    /// If writing or flushing a pong fails, the connection is discarded. If the
    /// next read completes a text or binary message in the same poll, this
    /// returns that one message or its binary error first. The next
    /// receive, send or close returns the original transport error before
    /// validation or I/O, and later calls return [`WebSocketError::Closed`].
    /// Otherwise this receive returns the transport error immediately without
    /// skipping control frames or waiting for more input.
    pub async fn recv_text(&mut self) -> Result<Option<String>, WebSocketError> {
        if let Some(message) = receive(|cx| poll_incoming(&mut self.0, cx, false)).await? {
            return Ok(Some(message));
        }

        // Taking the socket makes cancellation during the reply terminal.
        let mut closing = self.0.take_socket()?;
        let mut reply = CloseReply::WebSocket;
        poll_fn(|cx| reply.poll(&mut closing, self.0.keep_alive.as_mut(), cx)).await?;

        Ok(None)
    }

    /// Serializes one JSON value within the message limit and sends it as text.
    ///
    /// # Errors
    ///
    /// If the JSON exceeds the message limit ([`WebSocketError::SendTooLarge`])
    /// or serialization fails ([`WebSocketError::Encode`]), this method writes
    /// nothing and leaves the connection usable. All other errors end the connection.
    #[cfg(feature = "json")]
    pub async fn send_json<T: serde::Serialize + ?Sized>(
        &mut self,
        value: &T,
    ) -> Result<(), WebSocketError> {
        self.0.socket.as_mut().map_err(take_error)?;
        let limit = self.0.limit;
        let text = json::encode(value, limit)?;

        self.send_frame(Frame::text(text)).await
    }

    /// Sends and flushes a text message after any outstanding pongs.
    /// Use [`Self::split`] if both peers can send large messages at once.
    ///
    /// # Errors
    ///
    /// Checks for closure or a deferred pong failure before converting the text.
    /// If the text exceeds the message limit, this method returns
    /// [`WebSocketError::SendTooLarge`] without writing anything and leaves
    /// the connection usable. All other errors end the connection.
    /// Cancelling during I/O also ends the connection. The peer may already
    /// have received the message.
    pub async fn send_text(&mut self, text: impl Into<String>) -> Result<(), WebSocketError> {
        self.0.socket.as_mut().map_err(take_error)?;
        let frame = text_frame(text.into(), self.0.limit)?;

        self.send_frame(frame).await
    }

    async fn send_frame(&mut self, frame: Frame) -> Result<(), WebSocketError> {
        // Only restore the socket after a full send, including the flush.
        let mut socket = self.0.take_socket()?;
        socket.feed(frame).await.map_err(sanitize)?;
        poll_fn(|cx| poll_flush(&mut socket, self.0.keep_alive.as_mut(), cx)).await?;
        self.0.socket = Ok(socket);

        Ok(())
    }

    /// Sends a close frame without a status code and waits for the peer to finish the handshake.
    /// Messages that arrive before the peer's close frame are discarded.
    /// Up to two pongs left by earlier calls are written before the close frame,
    /// and nothing is read until that write finishes. Set a deadline, because
    /// the peer might not read or respond.
    ///
    /// # Errors
    ///
    /// Returns an error for a closed connection or a failed handshake, and
    /// [`WebSocketError::TimedOut`] when the limit of
    /// [`Self::keep_alive_timeout`] ends the wait. A transport error that
    /// [`Self::recv_text`] kept for the next call is returned in place of
    /// [`WebSocketError::Closed`].
    pub async fn close(mut self) -> Result<(), WebSocketError> {
        close(self.0.take_socket()?, self.0.keep_alive, None).await
    }

    /// Closes as in [`Self::close`], sending a status code and a reason.
    /// A longer reason is cut at the last UTF-8 character boundary at or
    /// before 123 bytes.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::close`]. A code that tungstenite disallows
    /// (such as 1005, 1006 or 1015) drops the connection without a close frame
    /// and returns [`WebSocketError::InvalidCloseCode`].
    pub async fn close_with(mut self, code: u16, reason: &str) -> Result<(), WebSocketError> {
        close(
            self.0.take_socket()?,
            self.0.keep_alive,
            Some((code, reason)),
        )
        .await
    }

    /// Splits this connection into a sender and a receiver, in that order.
    ///
    /// Configure the connection before splitting it. Both halves share the same
    /// message limit and keep-alive timer. Dropping the last half releases the
    /// stream without a close handshake.
    ///
    /// If both peers can send large messages at once, both must keep receiving
    /// so each writer can make progress. Select over the two loops once.
    /// Recreating a send in each iteration of `select!` cancels it whenever a
    /// receive wins, closing the connection if the send has started I/O.
    ///
    /// Here `outgoing` is an `mpsc::Receiver<String>`, which needs the `sync`
    /// feature of Tokio. Since `close` discards unread messages, one peer drops
    /// its last queue sender after receiving all needed replies and closes with
    /// a deadline. The other keeps its queue open. If the peer closes during a send, `recv_text`
    /// may return `None` before or after `send_text` returns [`WebSocketError::Closed`].
    ///
    /// ```no_run
    /// # use kelson_websocket::{WebSocket, WebSocketError};
    /// # use tokio::{io::{AsyncRead, AsyncWrite}, sync::mpsc, time::{timeout, Duration}};
    /// # async fn drive<S: AsyncRead + AsyncWrite + Unpin>(
    /// #     socket: WebSocket<S>, mut outgoing: mpsc::Receiver<String>, mut route: impl FnMut(String),
    /// # ) -> Result<(), Box<dyn std::error::Error>> {
    /// let (mut tx, mut rx) = socket.split();
    /// let read = async {
    ///     while let Some(message) = rx.recv_text().await? {
    ///         route(message);
    ///     }
    ///     Ok(())
    /// };
    /// let write = async {
    ///     while let Some(message) = outgoing.recv().await {
    ///         tx.send_text(message).await?;
    ///     }
    ///     Ok::<_, WebSocketError>(())
    /// };
    /// tokio::select! {
    ///     result = read => return result,
    ///     result = write => result?,
    /// }
    /// timeout(Duration::from_secs(5), tx.close()).await??;
    /// Ok(())
    /// # }
    /// ```
    pub fn split(self) -> (WebSocketSender<S>, WebSocketReceiver<S>) {
        split::split(self.0)
    }
}

impl<S> fmt::Debug for WebSocket<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebSocket")
            .field("closed", &self.0.socket.is_err())
            .field("limit", &self.0.limit)
            .finish_non_exhaustive()
    }
}
