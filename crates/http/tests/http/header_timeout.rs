use std::{io, time::Duration};

use axum::{
    Router,
    body::{Body, Bytes},
    routing::post,
};
use futures_util::stream;
use kelson_http::{Http, lifecycle::Lifecycle};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time,
};

use super::tcp::{expect_eof, open, probe, within};

const PARTIAL: &[u8] = b"GET /health/live HTTP/1.1\r\nHost: ";
const LIMIT: Duration = Duration::from_secs(10);
const PAST_LIMIT: Duration = Duration::from_secs(11);

#[tokio::test]
async fn the_default_timeout_starts_before_the_first_byte() {
    let lifecycle = Lifecycle::new();
    let (mut client, _) = open(Http::new(Router::new()), &lifecycle, b"").await;

    elapse(Duration::from_secs(25)).await;
    assert!(
        client
            .try_read(&mut [0])
            .is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock)
    );
    elapse(Duration::from_secs(6)).await;
    expect_eof(&mut client).await;
}

#[tokio::test]
async fn incomplete_headers_expire_even_if_the_client_keeps_sending() {
    let lifecycle = Lifecycle::new();
    let http = Http::new(Router::new()).header_read_timeout(LIMIT);
    let (mut client, _) = open(http, &lifecycle, PARTIAL).await;

    elapse(LIMIT / 2).await;
    client.write_all(b"local").await.unwrap();
    elapse(LIMIT / 2 + Duration::from_secs(1)).await;
    expect_eof(&mut client).await;
}

#[tokio::test]
async fn zero_closes_a_silent_connection() {
    let lifecycle = Lifecycle::new();
    let http = Http::new(Router::new()).header_read_timeout(Duration::ZERO);
    let (mut client, _) = open(http, &lifecycle, b"").await;

    expect_eof(&mut client).await;
}

#[tokio::test]
async fn disabled_and_unrepresentable_timeouts_leave_headers_open() {
    for timeout in [None, Some(Duration::MAX)] {
        let lifecycle = Lifecycle::new();
        let http = Http::new(Router::new()).header_read_timeout(timeout);
        let (mut client, _) = open(http, &lifecycle, PARTIAL).await;

        elapse(Duration::from_secs(60)).await;
        client
            .write_all(b"localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut response = String::new();
        within(client.read_to_string(&mut response)).await.unwrap();
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    }
}

#[tokio::test]
async fn an_idle_keep_alive_connection_gets_a_fresh_header_timeout() {
    let lifecycle = Lifecycle::new();
    let http = Http::new(Router::new()).header_read_timeout(LIMIT);
    let (mut client, _) = open(http, &lifecycle, b"").await;

    elapse(LIMIT / 2).await;
    probe(&mut client).await;
    elapse(LIMIT * 3 / 4).await;
    probe(&mut client).await;
    elapse(PAST_LIMIT).await;
    expect_eof(&mut client).await;
}

#[tokio::test]
async fn the_header_timeout_spares_the_body_handler_and_streaming_response() {
    const CONTINUE: &[u8] = b"HTTP/1.1 100 Continue\r\n\r\n";

    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let echo = post(|body: Bytes| async move {
        elapse(PAST_LIMIT).await;

        Body::from_stream(stream::once(async move {
            elapse(PAST_LIMIT).await;

            Ok::<_, io::Error>(body)
        }))
    });

    let http = Http::new(Router::new().route("/", echo)).header_read_timeout(LIMIT);
    let request = b"POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 4\r\n\
                    Expect: 100-continue\r\nConnection: close\r\n\r\n";
    let (mut client, _) = open(http, &lifecycle, request).await;
    let mut interim = [0; CONTINUE.len()];
    within(client.read_exact(&mut interim)).await.unwrap();
    assert_eq!(&interim, CONTINUE);

    elapse(PAST_LIMIT).await;
    client.write_all(b"echo").await.unwrap();
    let mut response = String::new();
    time::timeout(3 * LIMIT, client.read_to_string(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.contains("echo"), "{response}");
}

#[tokio::test]
async fn shutdown_waits_only_for_the_rest_of_the_header_timeout() {
    let lifecycle = Lifecycle::new();
    let http = Http::new(Router::new()).header_read_timeout(LIMIT);
    let (mut client, server) = open(http, &lifecycle, PARTIAL).await;

    elapse(LIMIT / 2).await;
    let _drain = lifecycle.quiesce();
    elapse(Duration::from_secs(1)).await;
    assert!(!server.is_finished());
    let address = client.peer_addr().unwrap();
    let error = within(TcpStream::connect(address)).await.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::ConnectionRefused);

    elapse(LIMIT / 2).await;
    within(server).await.unwrap().unwrap();
    expect_eof(&mut client).await;
}

// Keep the clock running for TCP I/O so it cannot jump ahead of the socket.
async fn elapse(duration: Duration) {
    time::pause();
    time::sleep(duration).await;
    time::resume();
}
