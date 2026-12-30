//! Opens a loopback connection and bounds the wait for each exchange.

use std::{io, time::Duration};

use axum::serve::ListenerExt;
use kelson_http::{Http, lifecycle::Lifecycle};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::JoinHandle,
    time,
};

// Queue the bytes before serving and wait for the server to accept this socket.
pub async fn open(
    http: Http,
    lifecycle: &Lifecycle,
    bytes: &[u8],
) -> (TcpStream, JoinHandle<io::Result<()>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    client.write_all(bytes).await.unwrap();
    let (accepted, mut ready) = mpsc::channel(1);
    let listener = listener.tap_io(move |_| accepted.try_send(()).unwrap());
    let server = tokio::spawn(http.serve_with_listener(listener, lifecycle.handle()));
    within(ready.recv()).await.unwrap();

    (client, server)
}

pub async fn probe(client: &mut TcpStream) {
    client
        .write_all(b"HEAD /health/live HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let mut lines = BufReader::new(client).lines();
    let status = within(lines.next_line()).await.unwrap().unwrap();
    assert!(status.starts_with("HTTP/1.1 200"), "{status}");
    while !within(lines.next_line()).await.unwrap().unwrap().is_empty() {}
}

pub async fn expect_eof(client: &mut TcpStream) {
    assert_eq!(within(client.read(&mut [0])).await.unwrap(), 0);
}

pub async fn within<T>(future: impl Future<Output = T>) -> T {
    time::timeout(Duration::from_secs(3), future).await.unwrap()
}
