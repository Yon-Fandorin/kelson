use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};

use axum::{
    Form, Json, Router,
    body::{Body, Bytes, to_bytes},
    extract::State,
    http::{Request, StatusCode, header},
    middleware::{Next, from_fn},
    routing::{get, post},
};
use futures_util::{StreamExt, stream};
use kelson_error::{builtin, testkit::assert_problem};
use kelson_http::{
    Http, RequestContext,
    lifecycle::{DrainOutcome, Lifecycle, Shutdown, SystemClock},
};
use tokio::{
    sync::{Notify, oneshot},
    time,
};
use tower::ServiceExt;

use super::support::{answered, call, fetch, send};

#[tokio::test]
async fn a_layer_can_refuse_after_admission_closes() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let deny = from_fn(|_: Request<Body>, _: Next| async { StatusCode::UNAUTHORIZED });
    let router = Http::new(Router::new())
        .without_compression()
        .layer(deny)
        .into_router(lifecycle.handle());
    let outcome = lifecycle
        .shutdown(&SystemClock, Shutdown::new(Duration::ZERO, Duration::ZERO))
        .await
        .unwrap();

    assert_eq!(outcome, DrainOutcome::Drained);
    assert_eq!(send(&router, "/", Body::empty()).await.status(), 401);
}

#[tokio::test(start_paused = true)]
async fn expiry_and_shutdown_win_over_a_body_that_ends_before_the_next_poll() {
    for (path, content_type, first, last) in [
        ("/bytes", "application/octet-stream", "a", "b"),
        ("/json", "application/json", "1", "2"),
        ("/form", "application/x-www-form-urlencoded", "a=", "1"),
    ] {
        let mut lifecycle = Lifecycle::new();
        lifecycle.mark_ready();
        let calls = Arc::new(AtomicUsize::new(0));
        let router = Http::new(extracting_routes(calls.clone())).into_router(lifecycle.handle());
        // A request whose body ends once its last part is sent.
        let held_open = || {
            let (complete, delayed) = oneshot::channel::<&str>();
            let parts = stream::iter([Ok(first)]).chain(stream::once(delayed));
            let request = Request::post(path)
                .header(header::CONTENT_TYPE, content_type)
                .body(Body::from_stream(parts))
                .unwrap();

            (complete, call(&router, request))
        };

        let (complete, request) = held_open();
        tokio::pin!(request);
        assert!(futures_util::poll!(&mut request).is_pending());
        advance_without_timer_delivery().await;
        complete.send(last).unwrap();
        let response = request.await;
        assert_eq!(response.status(), 504, "{path}");
        assert_problem(&response, builtin::TIMEOUT);
        assert_eq!(calls.load(SeqCst), 0, "{path}");

        // The extractor accepts the whole body.
        let (complete, request) = held_open();
        complete.send(last).unwrap();
        assert_eq!(request.await.status(), 200, "{path}");
        assert_eq!(calls.load(SeqCst), 1, "{path}");

        let (complete, request) = held_open();
        tokio::pin!(request);
        assert!(futures_util::poll!(&mut request).is_pending());
        let outcome = lifecycle
            .shutdown(&SystemClock, Shutdown::new(Duration::ZERO, Duration::ZERO))
            .await
            .unwrap();
        assert!(matches!(outcome, DrainOutcome::TimedOut { .. }));
        complete.send(last).unwrap();
        let response = request.await;
        assert_eq!(response.status(), 503, "{path}");
        assert_problem(&response, builtin::DRAINING);
        assert_eq!(calls.load(SeqCst), 1, "{path}");
    }
}

#[tokio::test(start_paused = true)]
async fn expiry_and_shutdown_win_over_a_handler_whose_wait_also_completes() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let completed = Arc::new(AtomicUsize::new(0));
    let count = completed.clone();
    let wake = Arc::new(Notify::new());
    let resume = wake.clone();
    let routes = Router::new().route(
        "/",
        post(move || {
            let count = count.clone();
            let resume = resume.clone();

            async move {
                resume.notified().await;
                count.fetch_add(1, SeqCst);
            }
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());
    let request = send(&router, "/", Body::empty());
    tokio::pin!(request);
    assert!(futures_util::poll!(&mut request).is_pending());

    advance_without_timer_delivery().await;
    wake.notify_one();
    let response = request.await;
    assert_eq!(response.status(), 504);
    assert_problem(&response, builtin::TIMEOUT);
    assert_eq!(completed.load(SeqCst), 0);

    wake.notify_one();
    assert_eq!(send(&router, "/", Body::empty()).await.status(), 200);
    assert_eq!(completed.load(SeqCst), 1);

    // Cancellation at the shutdown deadline wins in the same way.
    let request = send(&router, "/", Body::empty());
    tokio::pin!(request);
    assert!(futures_util::poll!(&mut request).is_pending());
    let outcome = lifecycle
        .shutdown(&SystemClock, Shutdown::new(Duration::ZERO, Duration::ZERO))
        .await
        .unwrap();
    assert!(matches!(outcome, DrainOutcome::TimedOut { .. }));
    wake.notify_one();
    let response = request.await;
    assert_eq!(response.status(), 503);
    assert_problem(&response, builtin::DRAINING);
    assert_eq!(completed.load(SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn a_streaming_response_is_outside_the_request_budget_and_permit() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route(
        "/",
        get(|ctx: RequestContext| async move {
            // The body produces its only chunk after the request budget has passed.
            Body::from_stream(stream::once(async move {
                time::sleep(Duration::from_secs(60)).await;
                assert_eq!(ctx.remaining(), Some(Duration::ZERO));

                Ok::<_, io::Error>("late")
            }))
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());

    let start = time::Instant::now();
    let request = Request::get("/").body(Body::empty()).unwrap();
    let response = router.oneshot(request).await.unwrap();
    assert_eq!(time::Instant::now() - start, Duration::ZERO);
    assert_eq!(response.status(), 200);
    let outcome = lifecycle
        .shutdown(&SystemClock, Shutdown::new(Duration::ZERO, Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(outcome, DrainOutcome::Drained);
    assert_eq!(to_bytes(response.into_body(), 64).await.unwrap(), "late");
}

#[tokio::test(start_paused = true)]
async fn a_stream_can_stop_when_admission_closes() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let events = get(|ctx: RequestContext| async move {
        let updates = stream::pending::<io::Result<Bytes>>();

        Body::from_stream(updates.take_until(async move { ctx.lifecycle().closed().await }))
    });
    let router = Http::new(Router::new().route("/", events)).into_router(lifecycle.handle());
    let response = fetch(&router, "/");
    tokio::pin!(response);
    assert!(futures_util::poll!(&mut response).is_pending());

    let _drain = lifecycle.quiesce();
    assert_eq!(answered(response).await.status(), 200);
}

// Advances the clock without yielding to the timer driver. The request
// will be polled because its input is ready, before the timer fires.
async fn advance_without_timer_delivery() {
    let jump = time::advance(Duration::from_secs(31));
    tokio::pin!(jump);
    assert!(futures_util::poll!(&mut jump).is_pending());
}

fn extracting_routes(calls: Arc<AtomicUsize>) -> Router {
    Router::new()
        .route("/bytes", post(count_request::<Bytes>))
        .route("/json", post(count_request::<Json<u32>>))
        .route("/form", post(count_request::<Form<Vec<(String, String)>>>))
        .with_state(calls)
}

async fn count_request<T>(State(calls): State<Arc<AtomicUsize>>, _: T) {
    calls.fetch_add(1, SeqCst);
}
