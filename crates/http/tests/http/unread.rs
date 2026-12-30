use std::{
    future, io,
    net::SocketAddr,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    task::{Context, Poll},
    time::Duration,
};

use axum::{
    Router,
    body::{Body, Bytes, HttpBody},
    extract,
    http::{HeaderValue, Request, StatusCode, Version, header},
    middleware::{Next, from_fn},
    response::Response,
    routing::{get, post},
};
use futures_util::{FutureExt, stream};
use http_body::Frame;
use kelson_error::{builtin, testkit::assert_problem};
use kelson_http::{
    Http, RequestTimeout,
    lifecycle::{DrainOutcome, Lifecycle, Shutdown, SystemClock},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time,
};

use super::support::{answered, call, send};

const DISCARDED: usize = 2 * 1024 * 1024;
const DISCARD_TIME: Duration = Duration::from_secs(5);
const STUCK: Duration = Duration::from_millis(500);

#[tokio::test]
async fn a_response_announces_that_an_unread_body_ends_the_connection() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(routes()).into_router(lifecycle.handle());

    for (path, status) in [
        ("/closed", 401),
        ("/missing", 404),
        ("/get", 405),
        ("/ignored", 200),
        ("/panic", 500),
    ] {
        let response = call(&router, sized(path, DISCARDED + 1)).await;
        assert_eq!(response.status(), status, "{path}");
        assert!(closes(&response), "{path}");
    }

    // The client has not sent the body that it asks to send.
    let waiting = expecting(Version::HTTP_11, &["100-Continue"]);
    assert!(closes(&call(&router, waiting).await));

    // A body that fails cannot be read to its end, whether the service or the application
    // meets the error, and whatever the body states about its end afterwards.
    let failing = || {
        let error = io::Error::other("broken");

        Body::from_stream(stream::iter([Err::<Bytes, _>(error)]))
    };

    for (path, status, body) in [
        ("/ignored", 200, failing()),
        ("/read", 400, failing()),
        ("/read", 400, Body::new(FailsThenEnds::default())),
    ] {
        let request = Request::post(path).body(body).unwrap();
        let response = call(&router, request).await;
        assert_eq!(response.status(), status, "{path}");
        assert!(closes(&response), "{path}");
    }
}

#[tokio::test]
async fn a_connection_stays_open_when_no_unread_body_is_left() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(routes()).into_router(lifecycle.handle());

    for (path, status) in [
        ("/closed", 401),
        ("/missing", 404),
        ("/get", 405),
        ("/ignored", 200),
        ("/panic", 500),
    ] {
        for length in [0, DISCARDED] {
            let response = call(&router, sized(path, length)).await;
            assert_eq!(response.status(), status, "{path}: {length}");
            assert!(!closes(&response), "{path}: {length}");
        }
    }

    // `unfold` panics when it is polled after its end, so this shows that a body read to its
    // end is not polled again.
    let chunks = stream::unfold(false, |sent| async move {
        (!sent).then_some((Ok::<_, io::Error>("ab"), true))
    });
    let read = Request::post("/read").body(Body::from_stream(chunks));
    let read = call(&router, read.unwrap()).await;
    assert!(read.status() == 200 && !closes(&read));

    // A body that the handler moved into its response is not unread.
    let echoed = call(&router, sized("/echo", 1000)).await;
    assert_eq!(echoed.body().len(), 1000);
    assert!(!closes(&echoed));

    // A client sends the body at once unless it asks for 100 Continue as hyper understands
    // it: over HTTP/1.1, in the last `Expect` header.
    for (version, expectations) in [
        (Version::HTTP_11, &["something"][..]),
        (Version::HTTP_11, &["100-continue", "something"]),
        (Version::HTTP_10, &["100-continue"]),
    ] {
        let response = call(&router, expecting(version, expectations)).await;
        assert!(!closes(&response), "{version:?} {expectations:?}");
    }

    // HTTP/2 has no such header.
    let mut second = sized("/ignored", DISCARDED + 1);
    *second.version_mut() = Version::HTTP_2;
    assert!(!closes(&call(&router, second).await));
}

// A handler that panics or runs out of time leaves its body like any other, and so does one
// that the shutdown deadline cancels.
#[tokio::test(start_paused = true)]
async fn an_unread_body_is_read_after_a_panic_timeout_or_shutdown() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(routes()).into_router(lifecycle.handle());

    for (path, status) in [("/panic", 500), ("/stuck", 504)] {
        let response = answered(call(&router, sized(path, DISCARDED))).await;
        assert_eq!(response.status(), status, "{path}");
        assert!(!closes(&response), "{path}");
    }

    // The 504 waits for nothing more. After a panic there is time for the rest to arrive.
    for (path, status, waited) in [("/stuck", 504, STUCK), ("/panic", 500, DISCARD_TIME)] {
        let start = time::Instant::now();
        let response = answered(call(&router, silent(path))).await;
        assert_eq!(time::Instant::now() - start, waited, "{path}");
        assert_eq!(response.status(), status, "{path}");
        assert!(closes(&response), "{path}");
    }

    let whole = call(&router, sized("/pending", 1));
    let missing = call(&router, silent("/pending"));
    tokio::pin!(whole, missing);
    assert!(futures_util::poll!(&mut whole).is_pending());
    assert!(futures_util::poll!(&mut missing).is_pending());
    let options = Shutdown::new(Duration::ZERO, Duration::ZERO);
    let outcome = lifecycle.shutdown(&SystemClock, options).await.unwrap();
    assert!(matches!(outcome, DrainOutcome::TimedOut { .. }));
    for (response, closed) in [(whole.await, false), (missing.await, true)] {
        assert_eq!(response.status(), 503);
        assert_problem(&response, builtin::DRAINING);
        assert_eq!(closes(&response), closed);
    }
}

// An HTTP/1 connection hands over one chunk each time it runs, so what has arrived is read
// in turns, also after the timeout. A body that never stops arriving must not hold the
// response back.
#[tokio::test(start_paused = true)]
async fn what_has_arrived_is_read_after_the_timeout() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(routes()).into_router(lifecycle.handle());

    for (chunks, closed) in [(10, false), (usize::MAX, true)] {
        let pulled = Arc::new(AtomicUsize::new(0));
        let count = pulled.clone();
        let mut arrived = false;
        // Every other poll brings a chunk.
        let body = Body::from_stream(stream::poll_fn(move |cx| {
            arrived = !arrived;
            if !arrived {
                cx.waker().wake_by_ref();

                return Poll::Pending;
            }

            let chunk = count.fetch_add(1, SeqCst);

            Poll::Ready((chunk < chunks).then_some(Ok::<_, io::Error>("a")))
        }));
        let request = Request::post("/stuck").body(body).unwrap();
        let response = answered(call(&router, request)).await;
        assert_eq!(response.status(), 504);
        assert_eq!(closes(&response), closed, "{chunks}");
        // The service stops after 1,024 chunks that arrive past the deadline.
        assert!(pulled.load(SeqCst) <= 1100, "{pulled:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_always_ready_body_stops_at_the_frame_limit_after_timeout() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(routes()).into_router(lifecycle.handle());

    let pulled = Arc::new(AtomicUsize::new(0));
    let count = pulled.clone();
    let chunks = (0..2048).map(move |_| {
        count.fetch_add(1, SeqCst);

        Ok::<_, io::Error>("a")
    });
    let body = Body::from_stream(stream::iter(chunks));

    let response = answered(send(&router, "/stuck", body)).await;
    assert_eq!(response.status(), 504);
    assert_eq!(pulled.load(SeqCst), 1024);
    assert!(closes(&response));
}

// Without a pause between chunks, the time limit on reading what is left could never end.
#[tokio::test(start_paused = true)]
async fn an_always_ready_body_gives_the_timer_a_turn() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(routes()).into_router(lifecycle.handle());

    let chunks = (0..2048).map(|_| Ok::<_, io::Error>("a"));
    let response = send(&router, "/ignored", Body::from_stream(stream::iter(chunks)));
    tokio::pin!(response);
    assert!(futures_util::poll!(&mut response).is_pending());
    let response = answered(response).await;
    assert_eq!(response.status(), 200);
    assert!(!closes(&response));
}

// The handler passes the deadline in the poll that finishes it, so its response is ready
// only after the request has run out of time.
#[tokio::test(start_paused = true)]
async fn a_late_response_keeps_a_connection_that_has_nothing_unread() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let late = post(|_: Bytes| async {
        let _ = time::advance(Duration::from_secs(31)).now_or_never();
    });
    let router = Http::new(Router::new().route("/", late)).into_router(lifecycle.handle());

    let response = send(&router, "/", Body::from("read")).await;
    assert!(response.status() == 200 && !closes(&response));
}

#[tokio::test(start_paused = true)]
async fn a_layer_can_refuse_without_waiting_for_the_upload() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let deny = from_fn(|_: extract::Request, _: Next| async { StatusCode::UNAUTHORIZED });
    let router = Http::new(routes())
        .layer(deny)
        .into_router(lifecycle.handle());
    let mut request = silent("/ignored");
    request
        .headers_mut()
        .insert(header::CONTENT_LENGTH, DISCARDED.into());

    let start = time::Instant::now();
    let response = answered(call(&router, request)).await;
    assert_eq!(time::Instant::now(), start);
    assert_eq!(response.status(), 401);
}

#[tokio::test(start_paused = true)]
async fn the_response_stands_when_the_unread_body_takes_too_long() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(routes()).into_router(lifecycle.handle());

    // The response waits for the body.
    let (chunks, mut late) = mpsc::channel::<io::Result<Bytes>>(1);
    let body = Body::from_stream(stream::poll_fn(move |cx| late.poll_recv(cx)));
    let sent = async {
        time::sleep(Duration::from_secs(3)).await;
        drop(chunks);
    };

    let start = time::Instant::now();
    let request = Request::post("/ignored").body(body).unwrap();
    let (response, ()) = answered(async { tokio::join!(call(&router, request), sent) }).await;
    assert_eq!(time::Instant::now() - start, Duration::from_secs(3));
    assert!(response.status() == 200 && !closes(&response));

    // It waits no longer than the request may take, and never longer than `DISCARD_TIME`.
    for (path, waited) in [
        ("/ignored", DISCARD_TIME),
        ("/unlimited", DISCARD_TIME),
        ("/brief", Duration::from_secs(2)),
    ] {
        let start = time::Instant::now();
        let response = answered(call(&router, silent(path))).await;
        assert_eq!(time::Instant::now() - start, waited, "{path}");
        assert!(response.status() == 200 && closes(&response), "{path}");
    }

    let request = call(&router, silent("/ignored"));
    tokio::pin!(request);
    assert!(futures_util::poll!(&mut request).is_pending());
    let options = Shutdown::new(Duration::ZERO, Duration::from_secs(1));
    let shutdown = lifecycle.shutdown(&SystemClock, options);
    let start = time::Instant::now();
    let (outcome, response) = answered(async { tokio::join!(shutdown, request) }).await;
    assert!(matches!(outcome.unwrap(), DrainOutcome::TimedOut { .. }));
    assert_eq!(time::Instant::now() - start, Duration::from_secs(1));
    assert!(response.status() == 200 && closes(&response));
}

// Only a real connection shows what hyper does: it sends 100 Continue when the body is first
// read, and reuses the connection only if nothing of the body is left.
#[tokio::test]
async fn a_client_that_waits_for_100_continue_keeps_a_connection_whose_body_was_read() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let address = serve(&lifecycle).await;

    let exchange = async {
        let mut stream = BufReader::new(TcpStream::connect(address).await.unwrap());
        let head = |path: &str, framing: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: {address}\r\nExpect: 100-continue\r\n{framing}\r\n\r\n"
            )
        };

        let length = DISCARDED + DISCARDED / 2;
        let long = head("/read", &format!("Content-Length: {length}"));
        stream.write_all(long.as_bytes()).await.unwrap();
        assert!(answer(&mut stream).await.starts_with("HTTP/1.1 100"));
        stream.write_all(&vec![b'a'; length]).await.unwrap();
        let rejected = answer(&mut stream).await;
        assert!(rejected.starts_with("HTTP/1.1 413"), "{rejected}");
        assert!(!rejected.contains("connection: close"), "{rejected}");

        let chunked = head("/read", "Transfer-Encoding: chunked");
        stream.write_all(chunked.as_bytes()).await.unwrap();
        assert!(answer(&mut stream).await.starts_with("HTTP/1.1 100"));
        stream.write_all(b"2\r\nab\r\n0\r\n\r\n").await.unwrap();
        let read = answer(&mut stream).await;
        assert!(read.starts_with("HTTP/1.1 200"), "{read}");
        assert!(!read.contains("connection: close"), "{read}");

        // Nothing reads this body, so the client is not told to send it.
        let ignored = head("/ignored", "Content-Length: 2");
        stream.write_all(ignored.as_bytes()).await.unwrap();
        let ignored = answer(&mut stream).await;
        assert!(ignored.starts_with("HTTP/1.1 200"), "{ignored}");
        assert!(ignored.contains("connection: close"), "{ignored}");
    };

    time::timeout(Duration::from_secs(10), exchange)
        .await
        .expect("the server should answer");
}

// hyper keeps a connection only if nothing of the last body is left on it. A panic leaves time
// to receive the rest, while a timeout reads only what has arrived, so its bodies here fit in
// the receive buffer of a server that has not read any of them. The handler of `/drop-panic`
// panics only when the timeout drops it.
#[tokio::test]
async fn a_connection_takes_the_next_request_after_a_panic_or_a_timeout() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let address = serve(&lifecycle).await;

    let exchange = async {
        for (path, status, length) in [
            ("/panic", 500, 300_000),
            ("/stuck", 504, 40 * 1024),
            ("/drop-panic", 500, 40 * 1024),
        ] {
            let mut stream = BufReader::new(TcpStream::connect(address).await.unwrap());
            let head = format!(
                "POST {path} HTTP/1.1\r\nHost: {address}\r\nContent-Length: {length}\r\n\r\n"
            );
            stream.write_all(head.as_bytes()).await.unwrap();
            stream.write_all(&vec![b'a'; length]).await.unwrap();
            let failed = answer(&mut stream).await;
            assert!(
                failed.starts_with(&format!("HTTP/1.1 {status}")),
                "{failed}"
            );
            assert!(!failed.contains("connection: close"), "{failed}");

            let next = format!("GET /get HTTP/1.1\r\nHost: {address}\r\n\r\n");
            stream.write_all(next.as_bytes()).await.unwrap();
            let next = answer(&mut stream).await;
            assert!(next.starts_with("HTTP/1.1 200"), "{path}: {next}");
        }
    };

    time::timeout(Duration::from_secs(10), exchange)
        .await
        .expect("the server should answer");
}

// The client states a length that is too long to discard and then sends nothing of it.
#[tokio::test]
async fn a_body_stated_to_be_too_long_to_discard_is_not_read() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let address = serve(&lifecycle).await;

    let exchange = async {
        let mut stream = BufReader::new(TcpStream::connect(address).await.unwrap());
        let length = DISCARDED + 1;
        let request = format!(
            "POST /ignored HTTP/1.1\r\nHost: {address}\r\nContent-Length: {length}\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let ignored = answer(&mut stream).await;
        assert!(ignored.starts_with("HTTP/1.1 200"), "{ignored}");
        assert!(ignored.contains("connection: close"), "{ignored}");
    };

    // Sooner than the service would give up on reading the body.
    time::timeout(Duration::from_secs(3), exchange)
        .await
        .expect("the server should answer at once");
}

fn routes() -> Router {
    Router::new()
        .route("/closed", post(|_: Bytes| async {}))
        .route_layer(from_fn(|_: extract::Request, _: Next| async {
            StatusCode::UNAUTHORIZED
        }))
        .route("/ignored", post(|| async {}))
        .route("/get", get(|| async {}))
        .route("/read", post(|_: Bytes| async {}))
        .route("/echo", post(|body: Body| async { body }))
        .route("/panic", post(fail))
        .route("/pending", post(future::pending::<()>))
        .route(
            "/stuck",
            post(future::pending::<()>).layer(RequestTimeout::new(STUCK)),
        )
        .route(
            "/drop-panic",
            post(fail_when_dropped).layer(RequestTimeout::new(STUCK)),
        )
        .route(
            "/brief",
            post(|| async {}).layer(RequestTimeout::new(Duration::from_secs(2))),
        )
        .route(
            "/unlimited",
            post(|| async {}).layer(RequestTimeout::new(Duration::MAX)),
        )
}

async fn fail() {
    panic!("private panic");
}

// Holds a guard that panics when the request times out.
async fn fail_when_dropped() {
    struct Guard;

    impl Drop for Guard {
        fn drop(&mut self) {
            panic!("private panic");
        }
    }

    let _guard = Guard;
    future::pending::<()>().await;
}

// Returns a POST whose body of `length` bytes is all there.
fn sized(path: &str, length: usize) -> Request<Body> {
    Request::post(path)
        .body(Body::from(vec![b'a'; length]))
        .unwrap()
}

// Returns a POST whose body never arrives.
fn silent(path: &str) -> Request<Body> {
    let body = Body::from_stream(stream::pending::<io::Result<Bytes>>());

    Request::post(path).body(body).unwrap()
}

// Returns a POST with one byte of body and the given `Expect` headers.
fn expecting(version: Version, expectations: &[&'static str]) -> Request<Body> {
    let mut request = sized("/ignored", 1);
    *request.version_mut() = version;
    for expectation in expectations {
        let value = HeaderValue::from_static(expectation);
        request.headers_mut().append(header::EXPECT, value);
    }

    request
}

fn closes(response: &Response<Bytes>) -> bool {
    response
        .headers()
        .get(header::CONNECTION)
        .is_some_and(|value| value == "close")
}

// Serves the routes on a loopback port and returns its address.
async fn serve(lifecycle: &Lifecycle) -> SocketAddr {
    let router = Http::new(routes()).into_router(lifecycle.handle());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(axum::serve(listener, router).into_future());

    address
}

// Reads one response from a connection and returns its head.
async fn answer(stream: &mut BufReader<TcpStream>) -> String {
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        let read = stream.read_line(&mut head).await.unwrap();
        assert_ne!(read, 0, "closed after {head:?}");
    }

    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .map_or(0, |length| length.parse().unwrap());
    stream.read_exact(&mut vec![0; length]).await.unwrap();

    head
}

// A body whose one frame is an error, after which it states that it has ended.
#[derive(Default)]
struct FailsThenEnds {
    failed: bool,
}

impl HttpBody for FailsThenEnds {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        self.failed = true;

        Poll::Ready(Some(Err(io::Error::other("broken"))))
    }

    fn is_end_stream(&self) -> bool {
        self.failed
    }
}
