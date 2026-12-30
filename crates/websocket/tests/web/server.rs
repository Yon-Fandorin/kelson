//! The server of the browser tests in `tests/web/main.rs`. It listens on `127.0.0.1:9797`, or on
//! the address in `KELSON_WEB_TEST_ADDRESS`, which the tests read when they are built.
//!
//! A second path segment tags a connection so another socket can observe a pong or a close.

use std::{collections::HashSet, env, error::Error, io, time::Duration};

use futures_util::{SinkExt, StreamExt};
use kelson_websocket::tungstenite::{
    Message as Frame,
    protocol::{CloseFrame, frame::coding::CloseCode},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::watch,
    time::{sleep, timeout},
};
use tokio_tungstenite::{WebSocketStream, accept_async};

const ADDRESS: &str = "127.0.0.1:9797";

// The echo server counts messages of this size and returns the total on "count".
const COUNTED_BYTES: usize = 1024 * 1024;

// How long a test waits for another connection to signal progress.
const SIGNAL_LIMIT: Duration = Duration::from_secs(5);

// How long `/deaf` stays silent before its one message, which is more than a client needs to fill
// every buffer on the way.
const DEAF_SILENCE: Duration = Duration::from_secs(3);

// Keep the socket open past the browser's ten-second observation window.
const HOLD_OPEN: Duration = Duration::from_secs(30);

type Failure = Box<dyn Error + Send + Sync>;

// A control connection can wait for another socket to close or answer a ping.
type Signals = watch::Sender<HashSet<String>>;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Failure> {
    let address = env::var("KELSON_WEB_TEST_ADDRESS").unwrap_or_else(|_| ADDRESS.to_owned());
    let listener = TcpListener::bind(address).await?;
    let (signals, _) = watch::channel(HashSet::new());

    loop {
        let (stream, _) = listener.accept().await?;
        let signals = signals.clone();
        tokio::spawn(async move {
            // A test ends its connections in every way there is, so a failure here says nothing.
            let _ = serve(stream, signals).await;
        });
    }
}

async fn serve(stream: TcpStream, signals: Signals) -> Result<(), Failure> {
    let request = peek_request(&stream).await?;
    let path = request.path.trim_start_matches('/');
    let (kind, tag) = match path.split_once('/') {
        Some((kind, tag)) => (kind, Some(tag.to_owned())),
        None => (path, None),
    };

    // The page may run again while this server stays up.
    if let Some(tag) = &tag {
        signals.send_modify(|tags| {
            tags.remove(&format!("closed/{tag}"));
            tags.remove(&format!("pong/{tag}"));
        });
    }

    let served = match kind {
        "echo" => echo(stream, &signals, tag.as_deref()).await,
        "raw" => raw(stream).await,
        "flood" => flood(stream, &request).await,
        "deaf" => deaf(stream).await,
        "stall" => stall(stream).await,
        "closing" => closing(stream).await,
        "close" => check_close(stream, &request).await,
        "refuse" => refuse(stream).await,
        _ => return Err("unknown test path".into()),
    };

    if let Some(tag) = tag {
        signals.send_modify(|tags| {
            tags.insert(format!("closed/{tag}"));
        });
    }

    served
}

async fn echo(stream: TcpStream, signals: &Signals, tag: Option<&str>) -> Result<(), Failure> {
    let mut socket = accept_async(stream).await?;
    let mut count = 0;
    while let Some(frame) = socket.next().await {
        match frame? {
            Frame::Text(text) if text.starts_with("closed/") || text.starts_with("pong/") => {
                let seen = wait_for_signal(signals, &text).await;
                socket.send(Frame::text(seen.to_string())).await?;
            },
            Frame::Text(text) if text == "ping" => {
                socket.send(Frame::Ping(Default::default())).await?;
            },
            Frame::Pong(_) if let Some(tag) = tag => {
                signals.send_modify(|tags| {
                    tags.insert(format!("pong/{tag}"));
                });
            },
            Frame::Text(text) if text == "close" => {
                socket
                    .close(Some(CloseFrame {
                        code: CloseCode::Policy,
                        reason: "denied".into(),
                    }))
                    .await?;
                drain(socket).await;
                break;
            },
            Frame::Text(text) if text == "drop" => break,
            Frame::Text(text) if text == "count" => {
                socket.send(Frame::text(count.to_string())).await?
            },
            Frame::Text(text) if text.len() == COUNTED_BYTES => count += 1,
            Frame::Text(text) => socket.send(Frame::Text(text)).await?,
            Frame::Close(_) => {
                socket.flush().await?;
                break;
            },
            _ => {},
        }
    }

    Ok(())
}

// Sends binary frames or a string of a requested UTF-8 length.
async fn raw(stream: TcpStream) -> Result<(), Failure> {
    let mut socket = accept_async(stream).await?;
    while let Some(frame) = socket.next().await {
        if let Frame::Text(command) = frame? {
            let frame = match command.as_str() {
                "binary" => Frame::binary(b"{}".as_slice()),
                "large" => Frame::binary([0; 10].to_vec()),
                size => Frame::text(sized_message(size.parse()?)),
            };
            socket.send(frame).await?;
        }
    }
    Ok(())
}

// Sends `count` messages of `bytes` bytes each at once, and then closes if `close` is given.
async fn flood(stream: TcpStream, request: &Request) -> Result<(), Failure> {
    let count: usize = request.parameter("count").ok_or("missing count")?.parse()?;
    let bytes: usize = request.parameter("bytes").ok_or("missing bytes")?.parse()?;
    let mut socket = accept_async(stream).await?;

    for _ in 0..count {
        socket.feed(Frame::text(sized_message(bytes))).await?;
    }

    socket.flush().await?;
    if request.parameter("close").is_some() {
        socket.close(None).await?;
    }

    drain(socket).await;

    Ok(())
}

// Reads nothing, and sends one message after a while.
async fn deaf(stream: TcpStream) -> Result<(), Failure> {
    let mut socket = accept_async(stream).await?;

    sleep(DEAF_SILENCE).await;
    socket.send(Frame::text("still_here")).await?;
    sleep(HOLD_OPEN).await;

    Ok(())
}

// Sends a close frame at once and keeps TCP open, so the browser stays in the closing handshake.
async fn closing(stream: TcpStream) -> Result<(), Failure> {
    let mut socket = accept_async(stream).await?;

    socket.close(None).await?;
    sleep(HOLD_OPEN).await;

    Ok(())
}

// A clean close tells the test that the first frame had the expected code and reason.
// Without a code in the URL, drop TCP after the frame to test a missing reply.
async fn check_close(stream: TcpStream, request: &Request) -> Result<(), Failure> {
    let mut socket = accept_async(stream).await?;
    let Some(Ok(Frame::Close(Some(frame)))) = socket.next().await else {
        return Err("expected a close frame with a code".into());
    };

    let Some(code) = request.parameter("code") else {
        return Ok(());
    };

    if u16::from(frame.code) != code.parse::<u16>()? || frame.reason != "x".repeat(121) {
        return Err("unexpected close code or reason".into());
    }

    socket.flush().await?;

    Ok(())
}

async fn refuse(mut stream: TcpStream) -> Result<(), Failure> {
    stream
        .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
        .await?;

    Ok(())
}

// Never answers the upgrade request.
async fn stall(mut stream: TcpStream) -> Result<(), Failure> {
    let mut buffer = [0; 1024];
    while stream.read(&mut buffer).await? > 0 {}

    Ok(())
}

async fn drain(mut socket: WebSocketStream<TcpStream>) {
    while let Some(Ok(_)) = socket.next().await {}
}

async fn wait_for_signal(signals: &Signals, signal: &str) -> bool {
    let mut tags = signals.subscribe();

    timeout(SIGNAL_LIMIT, tags.wait_for(|tags| tags.contains(signal)))
        .await
        .is_ok_and(|result| result.is_ok())
}

// Hangul takes three UTF-8 bytes per UTF-16 unit.
fn sized_message(bytes: usize) -> String {
    "가".repeat(bytes / 3) + &"a".repeat(bytes % 3)
}

// Reads the upgrade request without taking it from the stream, which the accepting side reads.
async fn peek_request(stream: &TcpStream) -> io::Result<Request> {
    let mut buffer = [0; 4096];
    let head = loop {
        let length = stream.peek(&mut buffer).await?;
        let head = String::from_utf8_lossy(&buffer[..length]);
        if head.contains("\r\n\r\n") {
            break head.into_owned();
        }

        if length == 0 || length == buffer.len() {
            return Err(io::ErrorKind::InvalidData.into());
        }

        sleep(Duration::from_millis(1)).await;
    };

    let mut lines = head.lines();
    let target = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .ok_or(io::ErrorKind::InvalidData)?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    Ok(Request {
        path: path.to_owned(),
        query,
    })
}

struct Request {
    path: String,
    query: Vec<(String, String)>,
}

impl Request {
    fn parameter(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}
