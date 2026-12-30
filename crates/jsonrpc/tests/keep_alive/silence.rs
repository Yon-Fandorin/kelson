use std::time::Duration;

use kelson_jsonrpc::{
    Connection, ConnectionError, Message, RawJson, decode, encode,
    error::{CodedError, Kind},
    extension,
    websocket::{Connector, WebSocket, WebSocketError},
};
use serde_json::Value;
use tokio::{
    io::{DuplexStream, duplex},
    net::TcpListener,
    time::{Instant, timeout},
};

// The limit that the connections under test keep. They ping after half of it.
const LIMIT: Duration = Duration::from_secs(30);

// Longer than anything here takes. A wait that a broken keep-alive never ends fails at this.
const HOUR: Duration = Duration::from_secs(3600);

#[tokio::test]
async fn the_connection_keeps_the_connectors_silence_limit() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/", listener.local_addr().unwrap());
    let accept = async {
        let (stream, _) = listener.accept().await.unwrap();

        WebSocket::accept(stream, &[]).await.unwrap()
    };
    let builder = Connector::default().keep_alive_timeout(Duration::from_millis(200));
    // The server keeps the connection open and never reads from it.
    let (client, _server) = tokio::join!(builder.connect(url), accept);

    let called = timeout(
        Duration::from_secs(30),
        Connection::from_websocket(client.unwrap())
            .unwrap()
            .call::<Value>("hello", ()),
    )
    .await
    .unwrap();

    assert_timed_out(&called.unwrap_err());
}

#[tokio::test(start_paused = true)]
async fn the_driver_preserves_the_socket_keep_alive_setting() {
    let (socket, _server) = pair().await;
    let client = Connection::builder().build_from_websocket(socket).unwrap();

    let quiet = timeout(HOUR, client.call::<Value>("hello", ())).await;

    assert!(quiet.is_err(), "{quiet:?}");

    let (socket, _server) = pair().await;
    let client = Connection::from_websocket(socket.keep_alive_timeout(LIMIT)).unwrap();
    let started = Instant::now();

    let called = timeout(HOUR, client.call::<Value>("hello", ())).await;
    let error = called.unwrap().unwrap_err();

    assert_timed_out(&error);
    assert_ends_at_limit(started);
}

#[tokio::test(start_paused = true)]
async fn a_silent_peer_ends_calls_subscriptions_and_receives() {
    let (socket, mut server) = pair().await;
    let mut client = Connection::from_websocket(socket.keep_alive_timeout(LIMIT)).unwrap();
    let negotiate = async {
        answer(&mut server, extension::initialize()).await;
    };
    let (initialized, ()) = tokio::join!(client.initialize(extension::initialize()), negotiate);
    initialized.unwrap();
    let subscribe = async {
        answer(&mut server, Value::Null).await;
    };
    let (subscription, ()) = tokio::join!(client.subscribe(&["a"], None), subscribe);
    let mut subscription = subscription.unwrap();
    let started = Instant::now();

    // The server reads nothing from here on.
    let all = async {
        tokio::join!(
            client.call::<Value>("hello", ()),
            client.recv(),
            subscription.recv(),
        )
    };
    let (called, received, event) = timeout(HOUR, all).await.unwrap();

    assert_ends_at_limit(started);
    assert_timed_out(&called.unwrap_err());
    assert_timed_out(&received.unwrap_err());
    assert_timed_out(&event.unwrap_err());
}

async fn pair() -> (WebSocket<DuplexStream>, WebSocket<DuplexStream>) {
    let (a, b) = duplex(4096);
    let (client, server) = tokio::join!(
        Connector::default().connect_stream(a, "ws://localhost/"),
        WebSocket::accept(b, &[])
    );

    (client.unwrap(), server.unwrap())
}

// Answers the next request with `result`.
async fn answer(server: &mut WebSocket<DuplexStream>, result: Value) {
    let text = server.recv_text().await.unwrap().unwrap();
    let Message::Request { id, .. } = decode(text.as_bytes()).unwrap() else {
        panic!("expected a request")
    };
    let result = RawJson::new(&result).unwrap();
    server
        .send_text(encode(&Message::Success { id, result }).unwrap())
        .await
        .unwrap();
}

fn assert_timed_out(error: &ConnectionError) {
    assert!(
        matches!(error, ConnectionError::WebSocket(WebSocketError::TimedOut)),
        "{error:?}"
    );
    assert_eq!(error.kind(), Kind::Unavailable);
}

// Asserts that the connection ended when its limit did, give or take the rounding of the timer.
fn assert_ends_at_limit(started: Instant) {
    let elapsed = started.elapsed();
    assert!(
        (LIMIT..=LIMIT + Duration::from_millis(10)).contains(&elapsed),
        "{elapsed:?}"
    );
}
