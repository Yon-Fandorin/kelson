use kelson_jsonrpc::{
    Connection, ConnectionError, Message, RawJson, Subscription, decode, encode, extension,
    websocket::{self, Connector, Origin, WebSocket, WebSocketError},
};
use serde_json::json;
use tokio::{
    io::{AsyncReadExt, DuplexStream, duplex},
    net::{TcpListener, TcpStream},
};

// Returns a client and the raw stream of an upgraded peer.
pub async fn raw_pair(capacity: usize) -> (Connection, DuplexStream) {
    let (a, mut b) = duplex(capacity);
    let (client, server) = tokio::join!(
        Connector::default().connect_stream(a, "ws://localhost/"),
        WebSocket::accept(&mut b, &[])
    );
    // The raw stream is free again once the server socket is gone.
    drop(server.unwrap());

    (Connection::from_websocket(client.unwrap()).unwrap(), b)
}

// Resumes a subscription and leaves the peer's stream free to inspect individual frames.
pub async fn subscribed_pair() -> (Connection, Subscription, DuplexStream) {
    let (a, mut b) = duplex(1024);
    let connect = async {
        let socket = Connector::default()
            .connect_stream(a, "ws://localhost/")
            .await
            .unwrap();
        let client = Connection::from_websocket(socket).unwrap();
        let subscription = client
            .resume("saved", extension::initialize())
            .await
            .unwrap();

        (client, subscription)
    };

    let accept = async {
        let mut server = WebSocket::accept(&mut b, &[]).await.unwrap();
        let text = server.recv_text().await.unwrap().unwrap();
        let Message::Request { id, .. } = decode(text.as_bytes()).unwrap() else {
            panic!("expected a resume request");
        };

        let mut reply = extension::initialize();
        reply["session_id"] = json!("saved");
        reply["subscribed"] = json!(true);
        let result = RawJson::new(&reply).unwrap();
        server
            .send_text(encode(&Message::Success { id, result }).unwrap())
            .await
            .unwrap();
    };

    let ((client, subscription), ()) = tokio::join!(connect, accept);

    (client, subscription, b)
}

pub async fn accept(
    listener: &TcpListener,
    allowed_origins: &[Origin],
) -> Result<WebSocket<TcpStream>, WebSocketError> {
    let (stream, _) = listener.accept().await.unwrap();

    WebSocket::accept(stream, allowed_origins).await
}

pub async fn read_request(stream: &mut TcpStream) -> Vec<u8> {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(stream.read_u8().await.unwrap());
    }

    request
}

// Connects to the loopback server and applies the RPC error classification.
pub async fn connect(url: &str) -> Result<Connection, ConnectionError> {
    let socket = websocket::connect(url).await?;

    Ok(Connection::from_websocket(socket).unwrap())
}
