use std::{
    io,
    pin::{Pin, pin},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Poll, Wake},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt, poll};
use kelson_websocket::{
    Origin, WebSocket, WebSocketError,
    tungstenite::{
        Error as TransportError, Message as Frame,
        client::IntoClientRequest,
        error::ProtocolError,
        handshake::client::Request,
        http::{HeaderValue, header::ORIGIN},
        protocol::{CloseFrame, frame::coding::CloseCode},
    },
};
use tokio::{
    io::{AsyncRead, AsyncWrite, DuplexStream, duplex},
    task::yield_now,
};
use tokio_tungstenite::{WebSocketStream, client_async};

pub const ORIGIN_URL: &str = "https://app.example.org";

pub const URL: &str = "ws://localhost/rpc";

pub const TIMEOUT: Duration = Duration::from_secs(10);

// Capacity of the in-memory pipe that `connect` uses; a message of twice this size fills it
// and blocks the writer.
pub const PIPE_BYTES: usize = 4096;

// Capacity of a pipe that holds the small messages of these tests without blocking.
pub const ROOMY_PIPE_BYTES: usize = 64 * 1024;

// Spare polls beyond the one that a receive or close needs for each incoming frame.
pub const SPARE_POLLS: usize = 32;

// Length of a server pong frame with a 125-byte payload.
pub const SERVER_PONG_BYTES: usize = 127;

// Message limit, and encoded message length, of `message_at_small_limit`.
pub const SMALL_LIMIT_BYTES: usize = 256;

// More pings than the pongs that fit in the write buffer beside the text frame of
// `message_at_small_limit` (516 for a server, 500 for a client), so a send that left its replies
// there would overfill it. Raise this if `WRITE_BUFFER_EXTRA_BYTES` in
// `src/native/config.rs` grows.
pub const MANY_PINGS: usize = 520;

// Each masked ping takes 131 bytes. Allow room for the surrounding text and close frames too.
pub const PINGS_PIPE_BYTES: usize = 256 * MANY_PINGS;

// The allowlist that admits the client of `request`.
pub static ALLOWED: LazyLock<Vec<Origin>> = LazyLock::new(|| vec![ORIGIN_URL.parse().unwrap()]);

// Returns the upgrade request of a client at the allowed origin.
pub fn request() -> Request {
    let mut request = URL.into_client_request().unwrap();
    request
        .headers_mut()
        .insert(ORIGIN, HeaderValue::from_static(ORIGIN_URL));

    request
}

pub async fn connect()
-> Result<(WebSocket<DuplexStream>, WebSocketStream<DuplexStream>), WebSocketError> {
    let (server, client) = duplex(PIPE_BYTES);

    upgrade(server, client).await
}

pub async fn upgrade<S: AsyncRead + AsyncWrite + Unpin>(
    server: S,
    client: DuplexStream,
) -> Result<(WebSocket<S>, WebSocketStream<DuplexStream>), WebSocketError> {
    upgrade_with_limit(server, client, kelson_websocket::MAX_MESSAGE_SIZE).await
}

pub async fn upgrade_with_limit<S: AsyncRead + AsyncWrite + Unpin>(
    server: S,
    client: DuplexStream,
    limit: usize,
) -> Result<(WebSocket<S>, WebSocketStream<DuplexStream>), WebSocketError> {
    let (accepted, connected) = tokio::join!(
        WebSocket::accept_with_limit(server, &ALLOWED, limit),
        client_async(request(), client),
    );

    Ok((accepted?, connected.unwrap().0))
}

// Returns a server and a client with `limit`, joined by a pipe of `pipe_bytes`.
pub async fn pair(
    pipe_bytes: usize,
    limit: usize,
) -> Result<(WebSocket<DuplexStream>, WebSocket<DuplexStream>), WebSocketError> {
    let (server, client) = duplex(pipe_bytes);
    let (accepted, connected) = tokio::join!(
        WebSocket::accept_with_limit(server, &ALLOWED, limit),
        kelson_websocket::Connector::default()
            .max_message_size(limit)
            .connect_stream(client, request()),
    );

    Ok((accepted?, connected?))
}

pub fn message_at_small_limit() -> (String, usize) {
    ("x".repeat(SMALL_LIMIT_BYTES), SMALL_LIMIT_BYTES)
}

// Keep a fixed prefix so small frames have the same size in every transport scenario.
pub fn sample_text(label: &str) -> String {
    format!("sample text message payload: {label}")
}

pub fn close_frame(code: CloseCode, reason: &str) -> Frame {
    Frame::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }))
}

// Sends `count` pings, which must be at least two: `ping(b'f')` first, `ping(b'l')` last and
// `ping(b'p')` in between.
pub async fn send_pings(
    peer: &mut WebSocketStream<DuplexStream>,
    count: usize,
) -> Result<(), TransportError> {
    peer.send(ping(b'f')).await?;
    for _ in 2..count {
        peer.send(ping(b'p')).await?;
    }

    peer.send(ping(b'l')).await?;

    Ok(())
}

// Returns a ping whose 125-byte payload repeats `fill`.
pub fn ping(fill: u8) -> Frame {
    Frame::Ping(vec![fill; 125].into())
}

// Returns the pong that answers `ping(fill)`.
pub fn pong(fill: u8) -> Frame {
    Frame::Pong(vec![fill; 125].into())
}

// Polls `future` up to `SPARE_POLLS` times and returns its output if it finishes.
pub async fn poll_bounded<F: Future>(mut future: Pin<&mut F>) -> Option<F::Output> {
    for _ in 0..SPARE_POLLS {
        if let Poll::Ready(output) = poll!(future.as_mut()) {
            return Some(output);
        }

        yield_now().await;
    }

    None
}

// Returns whether `error` is a transport error caused by an I/O error of `kind`.
pub fn is_io_error(error: &WebSocketError, kind: io::ErrorKind) -> bool {
    matches!(error, WebSocketError::Io(error) if error.kind() == kind)
}

// Asserts that a receive on `socket` delivers `expected` within `SPARE_POLLS` polls.
pub async fn assert_receives<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocket<S>,
    expected: &str,
) {
    let received = poll_bounded(pin!(socket.recv_text())).await;
    assert!(
        matches!(&received, Some(Ok(Some(message))) if message == expected),
        "expected {expected:?}, got {received:?}"
    );
}

// Asserts that the peer receives `frames` next, in this order.
pub async fn assert_next_frames(
    peer: &mut WebSocketStream<DuplexStream>,
    frames: impl IntoIterator<Item = Frame>,
) {
    for frame in frames {
        let received = peer.next().await;
        assert!(
            matches!(&received, Some(Ok(next)) if *next == frame),
            "expected {frame:?}, got {received:?}"
        );
    }
}

// Asserts that the peer sees the dropped connection and no further frame within `SPARE_POLLS`
// polls.
pub async fn assert_stream_dropped(peer: &mut WebSocketStream<DuplexStream>) {
    let end = poll_bounded(pin!(peer.next())).await;
    assert!(
        matches!(
            end,
            Some(
                None | Some(Err(TransportError::Protocol(
                    ProtocolError::ResetWithoutClosingHandshake
                )))
            )
        ),
        "the stream did not end, got {end:?}"
    );
}

// Counts how often its waker is woken.
#[derive(Default)]
pub struct WakeCount(AtomicUsize);

impl WakeCount {
    pub fn get(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
}

impl Wake for WakeCount {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}
