use std::{io, net::SocketAddr, time::Duration};

use kelson_jsonrpc::{
    Connection, Message, RawJson, decode, encode,
    websocket::{Connector, WebSocket},
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy},
    net::{TcpListener, TcpSocket, TcpStream},
    time::{sleep, timeout},
};

#[tokio::test]
async fn a_websocket_keeps_a_large_call_over_a_slow_tcp_link() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    // The link holds little of what it has not carried yet.
    let link = TcpSocket::new_v4().unwrap();
    link.set_recv_buffer_size(32 * 1024).unwrap();
    link.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let link = link.listen(1).unwrap();
    let url = format!("ws://{}/", link.local_addr().unwrap());
    tokio::spawn(carry_slowly(link, server.local_addr().unwrap()));

    let serve = async {
        let (stream, _) = server.accept().await.unwrap();
        let mut socket = WebSocket::accept(stream, &[]).await.unwrap();
        let text = socket.recv_text().await.unwrap().unwrap();
        let Message::Request { id, .. } = decode(text.as_bytes()).unwrap() else {
            panic!("no request");
        };
        let result = RawJson::new("stored").unwrap();
        socket
            .send_text(encode(&Message::Success { id, result }).unwrap())
            .await
            .unwrap();

        socket
    };
    let call = async {
        let builder = Connector::default().keep_alive_timeout(Duration::from_millis(1500));
        let client = Connection::from_websocket(builder.connect(url).await.unwrap()).unwrap();

        // It takes about four seconds to carry.
        let params = json!(["x".repeat(3 * 1024 * 1024)]);
        client.call::<Value>("upload", params).await
    };
    let both = async { tokio::join!(call, serve) };
    let (called, _socket) = timeout(Duration::from_secs(60), both).await.unwrap();

    assert_eq!(called.unwrap(), json!("stored"));
}

// Carries what the first client of `link` sends to `server` at 800 KiB a second, and what comes
// back as it comes.
async fn carry_slowly(link: TcpListener, server: SocketAddr) -> io::Result<()> {
    let (client, _) = link.accept().await?;
    let (mut from_client, mut to_client) = client.into_split();
    let (mut from_server, mut to_server) = TcpStream::connect(server).await?.into_split();
    tokio::spawn(async move { copy(&mut from_server, &mut to_client).await });
    let mut buffer = [0; 16 * 1024];
    loop {
        let read @ 1.. = from_client.read(&mut buffer).await? else {
            return Ok(());
        };
        to_server.write_all(&buffer[..read]).await?;
        sleep(Duration::from_millis(20)).await;
    }
}
