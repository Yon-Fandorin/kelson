use std::{
    future, io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::Request,
    http::StatusCode,
    middleware::{Next, from_fn},
    response::Response,
    routing::{get, post},
};
use futures_util::stream;
use kelson_error::{builtin, testkit::assert_problem};
use kelson_http::{
    Http, RequestContext, RequestTimeout,
    lifecycle::{DrainOutcome, Lifecycle, Shutdown, SystemClock},
};
use tokio::time;

use super::support::{answered, fetch, send};

#[tokio::test(start_paused = true)]
async fn the_innermost_layer_sets_the_request_timeout() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let wait = || get(future::pending::<()>);
    let routes = Router::new()
        .route("/default", wait())
        .nest(
            "/longer",
            Router::new().route("/up", wait()).layer(seconds(90)),
        )
        .nest_service(
            "/mounted",
            Router::new().route("/up", wait()).layer(seconds(90)),
        )
        .route("/shorter", wait().layer(seconds(5)))
        .route("/twice", wait().layer(seconds(5)).layer(seconds(90)))
        .route("/zero", wait().layer(seconds(0)));
    let all = Http::new(routes.clone().layer(seconds(60))).into_router(lifecycle.handle());
    let router = Http::new(routes).into_router(lifecycle.handle());
    let nested = Router::new().nest("/shop", router.clone());

    for (router, path, expected) in [
        (&router, "/default", 30),
        (&router, "/longer/up", 90),
        (&router, "/mounted/up", 90),
        (&router, "/shorter", 5),
        (&router, "/twice", 5),
        (&router, "/zero", 0),
        (&nested, "/shop/longer/up", 90),
        (&all, "/default", 60),
        (&all, "/longer/up", 90),
        (&all, "/shorter", 5),
    ] {
        let (response, elapsed) = timed(router, path).await;
        assert_eq!(elapsed, expected, "{path}");
        assert_eq!(response.status(), 504, "{path}");
        assert_problem(&response, builtin::TIMEOUT);
    }
}

#[tokio::test(start_paused = true)]
async fn the_timeout_counts_from_the_arrival_of_the_request() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let ran = Arc::new(AtomicUsize::new(0));
    let count = ran.clone();
    let slow = |seconds| {
        from_fn(move |request: Request, next: Next| async move {
            time::sleep(Duration::from_secs(seconds)).await;

            next.run(request).await
        })
    };

    let handler = get(move || {
        count.fetch_add(1, SeqCst);

        time::sleep(Duration::from_secs(25))
    });

    let routes = Router::new()
        .route(
            "/extended",
            handler.clone().layer(seconds(60)).layer(slow(20)),
        )
        .route("/late", handler.clone().layer(seconds(60)).layer(slow(40)))
        .route(
            "/covered",
            handler.clone().layer(slow(40)).layer(seconds(70)),
        )
        .route("/spent", handler.layer(seconds(5)).layer(slow(10)));
    let router = Http::new(routes).into_router(lifecycle.handle());

    for (path, status, expected, runs) in [
        ("/extended", 200, 45, 1),
        // The layer has not run yet when the default timeout expires.
        ("/late", 504, 30, 1),
        ("/covered", 200, 65, 2),
        // The handler does not start once its timeout has passed.
        ("/spent", 504, 10, 2),
    ] {
        let (response, elapsed) = timed(&router, path).await;
        assert_eq!(
            (response.status().as_u16(), elapsed),
            (status, expected),
            "{path}"
        );
        assert_eq!(ran.load(SeqCst), runs, "{path}");
    }
}

// The handler passes the earlier deadline before the service has seen the later one, so the
// timer and the change are both ready at its next poll.
#[tokio::test(start_paused = true)]
async fn an_extended_timeout_holds_when_the_earlier_one_passes_before_the_next_poll() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let late = get(|| time::advance(Duration::from_secs(31))).layer(seconds(60));
    let router = Http::new(Router::new().route("/", late)).into_router(lifecycle.handle());

    // A wait that took the two in random order could pass a single run by chance.
    for _ in 0..32 {
        assert_eq!(fetch(&router, "/").await.status(), 200);
    }
}

#[tokio::test(start_paused = true)]
async fn shutdown_can_cancel_a_request_with_an_unlimited_timeout() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let day = Duration::from_secs(24 * 60 * 60);
    let routes = Router::new()
        .route(
            "/",
            get(move |ctx: RequestContext| async move {
                assert_eq!(ctx.remaining(), None);
                time::sleep(3 * day).await;
            }),
        )
        .route("/read", post(|_: Bytes| async {}))
        .layer(RequestTimeout::new(Duration::MAX));
    let router = Http::new(routes).into_router(lifecycle.handle());
    assert_eq!(timed(&router, "/").await.1, 3 * day.as_secs());

    let silent = Body::from_stream(stream::pending::<io::Result<Bytes>>());
    let request = send(&router, "/read", silent);
    tokio::pin!(request);
    assert!(futures_util::poll!(&mut request).is_pending());
    let options = Shutdown::new(Duration::ZERO, Duration::from_secs(10));
    let shutdown = lifecycle.shutdown(&SystemClock, options);
    let start = time::Instant::now();
    let (outcome, response) = answered(async { tokio::join!(shutdown, request) }).await;
    assert!(matches!(outcome.unwrap(), DrainOutcome::TimedOut { .. }));
    assert_eq!(time::Instant::now() - start, Duration::from_secs(10));
    assert_eq!(response.status(), 503);
    assert_problem(&response, builtin::DRAINING);
}

#[tokio::test]
async fn the_layer_passes_requests_on_outside_the_service() {
    let routes = Router::new()
        .route("/", get(|| async { StatusCode::NO_CONTENT }))
        .layer(seconds(0));
    assert_eq!(fetch(&routes, "/").await.status(), 204);
}

fn seconds(timeout: u64) -> RequestTimeout {
    RequestTimeout::new(Duration::from_secs(timeout))
}

// Calls `path` and returns the seconds that the answer took.
async fn timed(router: &Router, path: &str) -> (Response<Bytes>, u64) {
    let start = time::Instant::now();
    let response = answered(fetch(router, path)).await;
    let elapsed = time::Instant::now() - start;
    assert_eq!(elapsed.subsec_nanos(), 0);

    (response, elapsed.as_secs())
}
