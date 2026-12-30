use std::net::Ipv4Addr;

use axum::serve::Listener;
use tokio::net::{TcpListener, TcpStream};

use super::with_nodelay;

#[tokio::test]
async fn an_accepted_connection_sends_small_messages_without_delay() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let mut listener = with_nodelay(listener);
    let _client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();

    let (stream, _) = listener.accept().await;

    assert!(stream.nodelay().unwrap());
}
