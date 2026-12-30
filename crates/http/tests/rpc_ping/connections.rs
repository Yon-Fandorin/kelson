use std::{future::pending, io, time::Duration};

use axum::serve::Listener;
use futures_util::{SinkExt, StreamExt};
use kelson_http::{
    Http,
    lifecycle::{DrainOutcome, Lifecycle, Shutdown, SystemClock},
};
use kelson_jsonrpc::{Id, Message, RawJson, decode, encode};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf, duplex, split},
    sync::mpsc,
    time::{Instant, sleep, timeout},
};
use tokio_tungstenite::{
    WebSocketStream, client_async,
    tungstenite::{self, client::IntoClientRequest, protocol::frame::coding::CloseCode},
};

use super::rpc_ping::{SILENCE_LIMIT, routes};

// The slowest link and the largest message that the limit of the example is made for.
const BYTES_PER_SECOND: usize = 32 * 1024;
const LARGE_BYTES: usize = 4_000_000;

const HOUR: Duration = Duration::from_secs(3600);

const PIPE_BYTES: usize = 4096;

#[tokio::test(start_paused = true)]
async fn large_messages_move_both_ways_over_a_slow_link() {
    let (lifecycle, connections) = serve();
    let (near, far) = duplex(PIPE_BYTES);
    let (client_end, client_relay) = duplex(PIPE_BYTES);
    connections.send(far).await.unwrap();
    slow_link(client_relay, near);
    let mut client = connect(client_end).await;
    let large = serde_json::json!(["x".repeat(LARGE_BYTES)]);
    let started = Instant::now();

    let echoed = call(&mut client, "large", large.clone()).await;

    assert_eq!(echoed, large);
    // Together the two transfers take longer than the time to the first idle ping.
    assert!(started.elapsed() > SILENCE_LIMIT / 2);
    let small = serde_json::json!(["small"]);
    assert_eq!(call(&mut client, "small", small.clone()).await, small);
    drop(lifecycle);
}

#[tokio::test(start_paused = true)]
async fn messages_that_need_no_reply_keep_the_connection() {
    let (lifecycle, connections) = serve();
    let (near, far) = duplex(PIPE_BYTES);
    connections.send(far).await.unwrap();
    let mut client = connect(near).await;

    let unanswered = [
        Message::Notification {
            method: "note".into(),
            params: None,
        },
        Message::Success {
            id: Id::String("unasked".into()),
            result: RawJson::default(),
        },
    ];
    for message in &unanswered {
        send(&mut client, message).await;
    }

    let params = serde_json::json!(["still here"]);
    assert_eq!(call(&mut client, "a", params.clone()).await, params);
    drop(lifecycle);
}

#[tokio::test(start_paused = true)]
async fn a_client_that_answers_pings_stays_connected() {
    let (lifecycle, connections) = serve();
    let (near, far) = duplex(PIPE_BYTES);
    connections.send(far).await.unwrap();
    let mut client = connect(near).await;
    let mut pings = 0;

    let quiet = timeout(HOUR, async {
        // The client answers each ping as it reads it.
        while let Some(frame) = client.next().await {
            assert!(frame.unwrap().is_ping());
            pings += 1;
        }
    })
    .await;

    assert!(quiet.is_err(), "{quiet:?}");
    let expected = HOUR.as_secs() / (SILENCE_LIMIT / 2).as_secs();
    assert!((expected - 1..=expected).contains(&pings), "{pings}");
    let params = serde_json::json!(["still here"]);
    assert_eq!(call(&mut client, "a", params.clone()).await, params);
    drop(lifecycle);
}

#[tokio::test(start_paused = true)]
async fn a_silent_client_is_dropped_after_the_limit() {
    let (lifecycle, connections) = serve();
    let (near, far) = duplex(PIPE_BYTES);
    connections.send(far).await.unwrap();
    let mut client = connect(near).await;
    let started = Instant::now();

    // Reading the stream under the client answers no ping.
    let mut received = Vec::new();
    timeout(HOUR, client.get_mut().read_to_end(&mut received))
        .await
        .unwrap()
        .unwrap();

    let elapsed = started.elapsed();
    assert!(
        (SILENCE_LIMIT..SILENCE_LIMIT + Duration::from_secs(1)).contains(&elapsed),
        "{elapsed:?}"
    );
    // The server sent one empty ping.
    assert_eq!(received, [0x89, 0x00]);
    drop(lifecycle);
}

#[tokio::test(start_paused = true)]
async fn shutdown_drains_even_when_the_client_never_answers_the_close() {
    let (lifecycle, connections) = serve();
    let (near, far) = duplex(PIPE_BYTES);
    connections.send(far).await.unwrap();
    let mut client = connect(near).await;
    let drain_timeout = Duration::from_secs(5);
    let started = Instant::now();
    let outcome = lifecycle
        .shutdown(&SystemClock, Shutdown::new(Duration::ZERO, drain_timeout))
        .await
        .unwrap();
    assert_eq!(outcome, DrainOutcome::Drained);
    // The example waits one second for the reply.
    let elapsed = started.elapsed();
    let second = Duration::from_secs(1);
    assert!((second..2 * second).contains(&elapsed), "{elapsed:?}");

    // Only read the frame after shutdown so the client cannot have replied.
    let frame = client.next().await.unwrap().unwrap();
    let tungstenite::Message::Close(Some(close)) = frame else {
        panic!("expected a close frame, got {frame:?}");
    };

    assert_eq!(close.code, CloseCode::Away);
    assert_eq!(close.reason, "server shutting down");
}

// Hands the server the connections that a test makes in memory, so that the virtual clock can
// run the example.
struct Pipes(mpsc::Receiver<DuplexStream>);

impl Listener for Pipes {
    type Io = DuplexStream;
    type Addr = ();

    async fn accept(&mut self) -> (DuplexStream, ()) {
        match self.0.recv().await {
            Some(stream) => (stream, ()),
            None => pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<()> {
        Ok(())
    }
}

// Serves the routes of the example on connections that the test sends.
fn serve() -> (Lifecycle, mpsc::Sender<DuplexStream>) {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(routes()).into_router(lifecycle.handle());
    let (connections, accepted) = mpsc::channel(1);
    tokio::spawn(async move { axum::serve(Pipes(accepted), router).await.unwrap() });

    (lifecycle, connections)
}

async fn connect(stream: DuplexStream) -> WebSocketStream<DuplexStream> {
    let request = "ws://localhost/rpc".into_client_request().unwrap();
    let (client, _) = client_async(request, stream).await.unwrap();

    client
}

// Makes one call and returns its result.
async fn call(
    client: &mut WebSocketStream<DuplexStream>,
    id: &str,
    params: serde_json::Value,
) -> serde_json::Value {
    let request = Message::Request {
        id: Id::String(id.into()),
        method: "echo".into(),
        params: Some(RawJson::new(&params).unwrap()),
    };

    send(client, &request).await;

    loop {
        let frame = timeout(HOUR, client.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let tungstenite::Message::Text(text) = frame {
            let Ok(Message::Success { result, .. }) = decode(text.as_bytes()) else {
                panic!("expected a result")
            };

            return result.parse().unwrap();
        }
    }
}

async fn send(client: &mut WebSocketStream<DuplexStream>, message: &Message) {
    let text = encode(message).unwrap();
    client.send(tungstenite::Message::text(text)).await.unwrap();
}

// Joins the two streams by a link that carries `BYTES_PER_SECOND` each way.
fn slow_link(client: DuplexStream, server: DuplexStream) {
    let (from_client, to_client) = split(client);
    let (from_server, to_server) = split(server);
    tokio::spawn(relay(from_client, to_server));
    tokio::spawn(relay(from_server, to_client));
}

async fn relay(mut from: ReadHalf<DuplexStream>, mut to: WriteHalf<DuplexStream>) {
    let mut buffer = [0; PIPE_BYTES];

    loop {
        let Ok(read @ 1..) = from.read(&mut buffer).await else {
            return;
        };

        sleep(Duration::from_secs(1) * read as u32 / BYTES_PER_SECOND as u32).await;
        if to.write_all(&buffer[..read]).await.is_err() {
            return;
        }
    }
}
