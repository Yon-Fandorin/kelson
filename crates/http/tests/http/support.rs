use std::{io, net::SocketAddr, time::Duration};

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    http::Request,
    response::Response,
};
use kelson_http::{
    Http,
    lifecycle::{DrainOutcome, Handle, Lifecycle, Shutdown, SystemClock},
    tokio,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
    time,
};
use tower::ServiceExt;

// Fails a paused test whose response never comes instead of leaving it waiting. The limit
// is longer than any wait of the tests, and paused time passes it at once.
pub async fn answered<T>(response: impl Future<Output = T>) -> T {
    time::timeout(Duration::from_secs(30 * 24 * 60 * 60), response)
        .await
        .expect("the service should answer")
}

pub async fn fetch(router: &Router, path: &str) -> Response<Bytes> {
    call(router, Request::get(path).body(Body::empty()).unwrap()).await
}

pub async fn send(router: &Router, path: &str, body: Body) -> Response<Bytes> {
    call(router, Request::post(path).body(body).unwrap()).await
}

pub async fn call(router: &Router, request: Request<Body>) -> Response<Bytes> {
    let response = router.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();

    Response::from_parts(parts, to_bytes(body, 65536).await.unwrap())
}

pub async fn start(service: Http, lifecycle: Handle) -> (SocketAddr, JoinHandle<io::Result<()>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(service.serve_with_listener(listener, lifecycle));

    (address, server)
}

// Waits for the server to exit on closed admission while a held permit keeps shutdown pending.
pub async fn close_admission_and_await_serve(
    lifecycle: Lifecycle,
    server: JoinHandle<io::Result<()>>,
) {
    let permit = lifecycle.handle().try_admit().unwrap();
    let stop = lifecycle.shutdown(
        &SystemClock,
        Shutdown::new(Duration::ZERO, Duration::from_secs(10)),
    );
    tokio::pin!(stop);
    assert!(futures_util::poll!(&mut stop).is_pending());
    time::timeout(Duration::from_secs(5), server)
        .await
        .expect("the server should stop once admission closes")
        .unwrap()
        .unwrap();

    drop(permit);
    assert_eq!(stop.await.unwrap(), DrainOutcome::Drained);
}

// Sends one `GET` with `headers` added and returns the client's address and the raw response.
pub async fn get_raw(address: SocketAddr, path: &str, headers: &str) -> (SocketAddr, String) {
    get_raw_for(address, &address.to_string(), path, headers).await
}

// Sends the same request as `get_raw` with the given `Host`.
pub async fn get_raw_for(
    address: SocketAddr,
    host: &str,
    path: &str,
    headers: &str,
) -> (SocketAddr, String) {
    let exchange = async {
        let mut stream = TcpStream::connect(address)
            .await
            .expect("serve should accept the connection");
        let peer = stream.local_addr().unwrap();
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n{headers}Connection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .await
            .expect("serve should answer the request");

        (peer, response)
    };

    time::timeout(Duration::from_secs(5), exchange)
        .await
        .expect("the server should answer")
}
