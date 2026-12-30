use std::{
    convert::Infallible,
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::{self, DefaultBodyLimit},
    http::{HeaderMap, HeaderValue, Request, header},
    routing::{MethodRouter, post},
};
use futures_util::{StreamExt, stream};
use http_body_util::{BodyExt, Full};
use kelson_error::{builtin, testkit::assert_problem};
use kelson_http::{Http, lifecycle::Lifecycle};
use tower_http::limit::RequestBodyLimitLayer;

use super::support::{call, send};

const LIMIT: usize = 2 * 1024 * 1024;

#[tokio::test]
async fn extractors_stop_at_the_body_limit_of_axum() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let disabled = || length().layer(DefaultBodyLimit::disable());
    let routes: Router = Router::new()
        .route("/default", length())
        .route("/lowered", length().layer(DefaultBodyLimit::max(9)))
        .route("/raised", length().layer(DefaultBodyLimit::max(2 * LIMIT)))
        .route("/disabled", disabled())
        .route(
            "/limit-layer",
            disabled().layer(RequestBodyLimitLayer::new(9)),
        )
        .route(
            "/text",
            post(|text: String| async move { text.len().to_string() }),
        );
    let router = Http::new(routes).into_router(lifecycle.handle());

    for (path, limit) in [
        ("/default", LIMIT),
        ("/text", LIMIT),
        ("/lowered", 9),
        ("/raised", 2 * LIMIT),
        ("/limit-layer", 9),
    ] {
        let accepted = send(&router, path, Body::from(vec![b'a'; limit])).await;
        assert_eq!(accepted.body(), &limit.to_string(), "{path}");

        let rejected = send(&router, path, Body::from(vec![b'a'; limit + 1])).await;
        assert_eq!(rejected.status(), 413, "{path}");
        assert_problem(&rejected, builtin::PAYLOAD_TOO_LARGE);
    }

    let length = 3 * LIMIT;
    let unlimited = send(&router, "/disabled", Body::from(vec![0; length])).await;
    assert_eq!(unlimited.body(), &length.to_string());

    // `RequestBodyLimitLayer` checks the announced length before the route runs.
    let announced = Request::post("/limit-layer")
        .header(header::CONTENT_LENGTH, 10)
        .body(Body::empty())
        .unwrap();
    assert_problem(&call(&router, announced).await, builtin::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn a_broken_body_is_an_invalid_request() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(Router::new().route("/", length())).into_router(lifecycle.handle());

    let chunks = [Ok(Bytes::from("ab")), Err(io::Error::other("private"))];
    let problem = send(&router, "/", Body::from_stream(stream::iter(chunks))).await;
    assert_eq!(problem.status(), 400);
    assert_problem(&problem, builtin::INVALID_REQUEST);
    assert!(!String::from_utf8_lossy(problem.body()).contains("private"));
}

#[tokio::test]
async fn a_handler_that_takes_no_body_runs_whatever_its_length() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route("/", post(|| async { "accepted" }));
    let router = Http::new(routes).into_router(lifecycle.handle());

    // The service stops reading at the chunk that takes the body past what it discards.
    let pulled = Arc::new(AtomicUsize::new(0));
    let count = pulled.clone();
    let chunks = stream::iter([LIMIT, 1, 1].map(|len| Ok::<_, io::Error>(vec![0; len])));
    let body = Body::from_stream(chunks.inspect(move |_| {
        count.fetch_add(1, SeqCst);
    }));
    assert_eq!(send(&router, "/", body).await.body(), "accepted");
    assert_eq!(pulled.load(SeqCst), 2);
}

#[tokio::test]
async fn a_body_read_from_the_request_has_no_limit_and_keeps_its_trailers() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    // The answer is the length of the body followed by the trailer of the request.
    let routes = Router::new().route(
        "/",
        post(|request: extract::Request| async move {
            let collected = request.into_body().collect().await.unwrap();
            let checksum = collected
                .trailers()
                .map(|trailers| trailers["checksum"].clone());

            format!("{} {checksum:?}", collected.to_bytes().len())
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());

    let length = 5 * 1024 * 1024;
    let mut trailers = HeaderMap::new();
    trailers.insert("checksum", HeaderValue::from_static("abc"));
    let body = Full::new(Bytes::from(vec![0; length]))
        .with_trailers(async move { Some(Ok::<_, Infallible>(trailers)) });
    let response = send(&router, "/", Body::new(body)).await;
    assert_eq!(response.body(), &format!("{length} Some(\"abc\")"));
}

fn length() -> MethodRouter {
    post(|body: Bytes| async move { body.len().to_string() })
}
