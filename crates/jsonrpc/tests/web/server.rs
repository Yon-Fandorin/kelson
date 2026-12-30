//! The server of the browser tests in `tests/web/main.rs`. It listens on `127.0.0.1:9797`, or on
//! the address in `KELSON_WEB_TEST_ADDRESS`, which the tests read when they are built.
//!
//! The path of a connection picks what it does, as in `/rpc`. A second segment, as in
//! `/rpc/<tag>`, lets a test ask on another connection whether this one has closed. It is not a
//! query, which `WebSocket::accept` refuses.

use std::{collections::HashSet, env, error::Error, io, time::Duration};

use futures_util::{SinkExt, StreamExt};
use kelson_jsonrpc::{
    Id, Message, RawJson, decode, encode, extension,
    websocket::{Origin, WebSocket, tungstenite::Message as Frame},
};
use serde_json::{Value, json};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
    time::{sleep, timeout},
};
use tokio_tungstenite::{WebSocketStream, accept_async};

const ADDRESS: &str = "127.0.0.1:9797";

// How long a test waits for another connection to close.
const CLOSE_LIMIT: Duration = Duration::from_secs(5);

// How long `/deaf` stays silent before its one message, which is more than a client needs to fill
// every buffer on the way.
const DEAF_SILENCE: Duration = Duration::from_secs(3);

// Keep the socket open past the browser's ten-second observation window.
const HOLD_OPEN: Duration = Duration::from_secs(30);

type Failure = Box<dyn Error + Send + Sync>;

// The tags of the connections that have closed.
type Closed = watch::Sender<HashSet<String>>;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Failure> {
    let address = env::var("KELSON_WEB_TEST_ADDRESS").unwrap_or_else(|_| ADDRESS.to_owned());
    let listener = TcpListener::bind(address).await?;
    let (closed, _) = watch::channel(HashSet::new());

    loop {
        let (stream, _) = listener.accept().await?;
        let closed = closed.clone();
        tokio::spawn(async move {
            // A test ends its connections in every way there is, so a failure here says nothing.
            let _ = serve(stream, closed).await;
        });
    }
}

async fn serve(stream: TcpStream, closed: Closed) -> Result<(), Failure> {
    let request = peek_request(&stream).await?;
    let path = request.path.trim_start_matches('/');
    let (kind, tag) = match path.split_once('/') {
        Some((kind, tag)) => (kind, Some(tag.to_owned())),
        None => (path, None),
    };

    // The page may run again while this server stays up.
    if let Some(tag) = &tag {
        closed.send_modify(|tags| {
            tags.remove(tag);
        });
    }

    let served = match kind {
        "rpc" => rpc(stream, &request, &closed).await,
        "raw" => raw(stream).await,
        "flood" => flood(stream, &request).await,
        "deaf" => deaf(stream).await,
        "closing" => closing(stream).await,
        "close" => check_close(stream).await,
        _ => Err("unknown test path".into()),
    };

    if let Some(tag) = tag {
        closed.send_modify(|tags| {
            tags.insert(tag);
        });
    }

    served
}

// Handles calls and notifications over a WebSocket.
async fn rpc(stream: TcpStream, request: &Request, closed: &Closed) -> Result<(), Failure> {
    // The page of the test runner is served from a port of its own on this machine.
    let origin = request
        .origin
        .as_deref()
        .filter(|origin| origin.starts_with("http://127.0.0.1:"))
        .ok_or("the origin is not a page on this machine")?;
    let origin: Origin = origin.parse()?;
    let mut socket = WebSocket::accept(stream, &[origin]).await?;

    while let Some(text) = socket.recv_text().await? {
        let message = decode(text.as_bytes())?;
        match message {
            Message::Request { id, method, params } => {
                let result = match method.as_str() {
                    "echo" => params.unwrap_or_default(),
                    "closed" => {
                        let params = params.ok_or("closed needs a tag")?;
                        let [tag]: [String; 1] = params.parse()?;

                        RawJson::new(&wait_for_close(closed, &tag).await)?
                    },
                    extension::INITIALIZE => RawJson::new(&extension::initialize())?,
                    extension::SUBSCRIBE => {
                        let result = RawJson::default();
                        socket
                            .send_text(encode(&Message::Success { id, result })?)
                            .await?;
                        let event = notification(extension::EVENT, json!({"type": "ready"}))?;
                        socket.send_text(encode(&event)?).await?;

                        continue;
                    },
                    "stream" => {
                        for item in ["first", "second"] {
                            socket
                                .send_text(encode(&notification("item", json!([item]))?)?)
                                .await?;
                        }

                        RawJson::new(&"done")?
                    },
                    _ => return Err("unknown request".into()),
                };

                socket
                    .send_text(encode(&Message::Success { id, result })?)
                    .await?;
            },
            Message::Notification { method, params } => match method.as_str() {
                "tell" => {
                    let told = Message::Notification {
                        method: "told".into(),
                        params,
                    };
                    socket.send_text(encode(&told)?).await?;
                },
                "ask_me" => {
                    let ask = Message::Request {
                        id: Id::String("ask".into()),
                        method: "ask".into(),
                        params: None,
                    };
                    socket.send_text(encode(&ask)?).await?;
                },
                "close" => return Ok(socket.close_with(1008, "denied").await?),
                // Ends TCP without a closing handshake.
                "drop" => return Ok(()),
                _ => return Err("unknown notification".into()),
            },
            Message::Success { result, .. } => {
                let answer: Value = result.parse()?;
                socket
                    .send_text(encode(&notification("answered", json!([answer]))?)?)
                    .await?;
            },
            Message::Failure { .. } => return Err("the client failed a request".into()),
        }
    }

    Ok(())
}

// Sends the frames a test requests, including ones that `kelson-jsonrpc` rejects.
async fn raw(stream: TcpStream) -> Result<(), Failure> {
    let mut socket = accept_async(stream).await?;

    while let Some(frame) = socket.next().await {
        let Frame::Text(text) = frame? else {
            continue;
        };

        let Message::Notification { method, params } = decode(text.as_bytes())? else {
            return Err("expected a notification".into());
        };

        let frame = match (method.as_str(), params) {
            ("text", Some(params)) => {
                let [text]: [String; 1] = params.parse()?;

                Frame::text(text)
            },
            ("binary", None) => Frame::binary(b"{}".as_slice()),
            _ => return Err("unknown notification".into()),
        };

        socket.send(frame).await?;
    }

    Ok(())
}

// Sends `count` messages of `bytes` bytes each at once, and then closes if `close` is given.
async fn flood(stream: TcpStream, request: &Request) -> Result<(), Failure> {
    let count: usize = request.parameter("count").ok_or("missing count")?.parse()?;
    let bytes: usize = request.parameter("bytes").ok_or("missing bytes")?.parse()?;
    let mut socket = accept_async(stream).await?;

    for _ in 0..count {
        socket.feed(Frame::text(sized_message(bytes)?)).await?;
    }

    socket.flush().await?;
    if request.parameter("close").is_some() {
        socket.close(None).await?;
    }

    drain(socket).await;

    Ok(())
}

// Waits for the client to fill the send buffer before reading its messages.
async fn deaf(stream: TcpStream) -> Result<(), Failure> {
    let mut socket = accept_async(stream).await?;

    sleep(DEAF_SILENCE).await;
    socket
        .send(Frame::text(r#"{"jsonrpc":"2.0","method":"still_here"}"#))
        .await?;
    sleep(Duration::from_secs(1)).await;
    drain(socket).await;

    Ok(())
}

// Sends a close frame at once and keeps TCP open, so the browser stays in the closing handshake.
async fn closing(stream: TcpStream) -> Result<(), Failure> {
    let mut socket = accept_async(stream).await?;

    socket.close(None).await?;
    sleep(HOLD_OPEN).await;

    Ok(())
}

// Drops the connection after the close frame to simulate a missing reply.
async fn check_close(stream: TcpStream) -> Result<(), Failure> {
    let mut socket = accept_async(stream).await?;
    let Some(Ok(Frame::Close(Some(_)))) = socket.next().await else {
        return Err("expected a close frame with a code".into());
    };

    Ok(())
}

async fn drain(mut socket: WebSocketStream<TcpStream>) {
    while let Some(Ok(_)) = socket.next().await {}
}

async fn wait_for_close(closed: &Closed, tag: &str) -> bool {
    let mut tags = closed.subscribe();

    timeout(CLOSE_LIMIT, tags.wait_for(|tags| tags.contains(tag)))
        .await
        .is_ok()
}

fn notification(method: &str, params: Value) -> Result<Message, Failure> {
    Ok(Message::Notification {
        method: method.into(),
        params: Some(RawJson::new(&params)?),
    })
}

// Returns a notification of exactly `bytes` bytes, filled with Hangul, whose characters take three
// bytes each and one UTF-16 unit.
fn sized_message(bytes: usize) -> Result<String, Failure> {
    const HEAD: &str = r#"{"jsonrpc":"2.0","method":"sized","params":[""#;

    const TAIL: &str = r#""]}"#;

    let fill = bytes
        .checked_sub(HEAD.len() + TAIL.len())
        .ok_or("too few bytes for a message")?;
    let message = [HEAD, &"가".repeat(fill / 3), &"a".repeat(fill % 3), TAIL].concat();

    Ok(message)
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
    let origin = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("origin"))
        .map(|(_, value)| value.trim().to_owned());

    Ok(Request {
        path: path.to_owned(),
        query,
        origin,
    })
}

struct Request {
    path: String,
    query: Vec<(String, String)>,
    origin: Option<String>,
}

impl Request {
    fn parameter(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}
