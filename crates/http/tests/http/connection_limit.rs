use std::{net::SocketAddr, num::NonZeroUsize, time::Duration};

use axum::{
    Router,
    serve::{Listener, ListenerExt},
};
use kelson_http::{Http, lifecycle::Lifecycle, tokio};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time,
};

use super::support::{close_admission_and_await_serve, get_raw, start};

const PROBE: &[u8] = b"GET /health/live HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";

#[tokio::test]
async fn a_full_listener_waits_to_accept_until_the_first_connection_ends() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let first = TcpStream::connect(address).await.unwrap();
    let mut second = TcpStream::connect(address).await.unwrap();
    second.write_all(PROBE).await.unwrap();

    // Both clients are already queued when the server first polls the listener.
    let (listener, mut peers) = track_accepts(listener);
    let service = Http::new(Router::new())
        .max_connections(NonZeroUsize::MIN)
        .header_read_timeout(None);
    let server = tokio::spawn(service.serve_with_listener(listener, lifecycle.handle()));
    assert_eq!(peers.recv().await.unwrap(), first.local_addr().unwrap());
    assert!(peers.is_empty());

    drop(first);
    expect_live(&mut second).await;
    assert_eq!(peers.try_recv().unwrap(), second.local_addr().unwrap());
    close_admission_and_await_serve(lifecycle, server).await;
}

#[tokio::test]
async fn closing_admission_stops_a_listener_waiting_for_a_slot() {
    let lifecycle = Lifecycle::new();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (listener, mut peers) = track_accepts(listener);
    let service = Http::new(Router::new())
        .max_connections(NonZeroUsize::MIN)
        .header_read_timeout(None);
    let server = service.serve_with_listener(listener, lifecycle.handle());
    tokio::pin!(server);
    tokio::select! {
        result = &mut server => panic!("server stopped before shutdown: {result:?}"),
        peer = peers.recv() => assert_eq!(peer.unwrap(), client.local_addr().unwrap()),
    }

    // Poll only the server so the connection task cannot give back its slot yet.
    let _drain = lifecycle.quiesce();
    assert!(futures_util::poll!(&mut server).is_pending());
    assert!(peers.is_closed());
    time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn close_when_full_closes_only_the_new_connection_without_a_response() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let service = Http::new(Router::new())
        .close_when_full()
        .max_connections(NonZeroUsize::MIN)
        .header_read_timeout(None);
    let (address, server) = start(service, lifecycle.handle()).await;
    let mut first = TcpStream::connect(address).await.unwrap();
    let mut second = TcpStream::connect(address).await.unwrap();
    let read = time::timeout(Duration::from_secs(5), second.read(&mut [0]))
        .await
        .unwrap();
    assert_eq!(read.unwrap(), 0);

    first.write_all(PROBE).await.unwrap();
    expect_live(&mut first).await;
    close_admission_and_await_serve(lifecycle, server).await;
}

#[tokio::test]
async fn an_unset_or_oversized_limit_allows_concurrent_connections() {
    for service in [
        Http::new(Router::new()).close_when_full(),
        Http::new(Router::new()).max_connections(NonZeroUsize::MAX),
    ] {
        let mut lifecycle = Lifecycle::new();
        lifecycle.mark_ready();
        let (address, server) = start(service, lifecycle.handle()).await;
        let idle = TcpStream::connect(address).await.unwrap();
        let (_, response) = get_raw(address, "/health/live", "").await;
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        drop(idle);
        close_admission_and_await_serve(lifecycle, server).await;
    }
}

async fn expect_live(stream: &mut TcpStream) {
    let mut response = String::new();
    time::timeout(Duration::from_secs(5), stream.read_to_string(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
}

fn track_accepts(
    listener: TcpListener,
) -> (
    impl Listener<Io = TcpStream, Addr = SocketAddr>,
    mpsc::UnboundedReceiver<SocketAddr>,
) {
    let (accepted, peers) = mpsc::unbounded_channel();
    let listener = listener.tap_io(move |stream| {
        accepted.send(stream.peer_addr().unwrap()).unwrap();
    });

    (listener, peers)
}
