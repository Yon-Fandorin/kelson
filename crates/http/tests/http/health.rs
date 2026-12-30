use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    body::Body,
    http::{Method, Request, header},
    routing::get,
};
use kelson_error::{Kind, builtin, testkit::assert_problem};
use kelson_http::{
    Http,
    lifecycle::{DrainOutcome, Lifecycle, Shutdown, SystemClock},
};
use tokio::time;

use super::support::{call, fetch, send};

#[tokio::test(start_paused = true)]
async fn probes_follow_readiness_while_admitted_work_drains() {
    let mut lifecycle = Lifecycle::new();
    let routes = Router::new().route("/", get(|| async { "ok" })).route(
        "/slow",
        get(|| async {
            time::sleep(Duration::from_secs(4)).await;

            "done"
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());
    assert_eq!(fetch(&router, "/health/live").await.status(), 200);
    assert_eq!(fetch(&router, "/health/startup").await.status(), 503);
    assert_eq!(fetch(&router, "/health/ready").await.status(), 503);
    let starting = fetch(&router, "/").await;
    assert_eq!(starting.status(), 503);
    assert_eq!(starting.headers()[header::RETRY_AFTER], "1");
    assert_problem(&starting, Kind::Unavailable.default_code());

    lifecycle.mark_ready();
    assert_eq!(fetch(&router, "/health/startup").await.status(), 200);
    assert_eq!(fetch(&router, "/health/ready").await.status(), 200);
    let worker = fetch(&router, "/slow");
    tokio::pin!(worker);
    assert!(futures_util::poll!(&mut worker).is_pending());

    let stop = lifecycle.shutdown(
        &SystemClock,
        Shutdown::new(Duration::from_secs(2), Duration::from_secs(5)),
    );
    tokio::pin!(stop);
    assert!(futures_util::poll!(&mut stop).is_pending());
    assert_eq!(fetch(&router, "/health/ready").await.status(), 503);
    assert_eq!(fetch(&router, "/health/startup").await.status(), 200);
    assert_eq!(fetch(&router, "/").await.status(), 200);

    time::advance(Duration::from_secs(3)).await;
    assert!(futures_util::poll!(&mut stop).is_pending());
    let closed = fetch(&router, "/").await;
    assert_eq!(closed.status(), 503);
    assert_eq!(closed.headers()[header::RETRY_AFTER], "1");
    assert_problem(&closed, builtin::DRAINING);
    assert_eq!(fetch(&router, "/health/live").await.status(), 200);
    assert_eq!(fetch(&router, "/health/startup").await.status(), 200);

    assert_eq!(worker.await.body(), "done");
    assert_eq!(stop.await.unwrap(), DrainOutcome::Drained);
    assert_problem(&fetch(&router, "/").await, builtin::DRAINING);
}

#[tokio::test(start_paused = true)]
async fn a_readiness_check_changes_only_the_ready_probe() {
    let mut lifecycle = Lifecycle::new();
    let ready = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let check_ready = Arc::clone(&ready);
    let check_calls = Arc::clone(&calls);
    let routes = Router::new().route("/", get(|| async { "ok" }));
    let router = Http::new(routes)
        .ready_when(move || {
            check_calls.fetch_add(1, Ordering::Relaxed);

            check_ready.load(Ordering::Relaxed)
        })
        .into_router(lifecycle.handle());

    let response = fetch(&router, "/health/ready").await;
    assert_eq!(response.status(), 503);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(calls.load(Ordering::Relaxed), 0);

    lifecycle.mark_ready();
    let response = fetch(&router, "/health/ready").await;
    assert_eq!(response.status(), 503);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(calls.load(Ordering::Relaxed), 1);

    for path in ["/health/live", "/health/startup"] {
        let response = fetch(&router, path).await;
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }

    assert_eq!(fetch(&router, "/").await.status(), 200);
    assert_eq!(calls.load(Ordering::Relaxed), 1);

    ready.store(true, Ordering::Relaxed);
    let response = fetch(&router, "/health/ready").await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(calls.load(Ordering::Relaxed), 2);

    for (is_ready, status, expected_calls) in [(true, 200, 3), (false, 503, 4)] {
        ready.store(is_ready, Ordering::Relaxed);
        let request = Request::builder()
            .method(Method::HEAD)
            .uri("/health/ready")
            .body(Body::empty())
            .unwrap();
        let response = call(&router, request).await;
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(calls.load(Ordering::Relaxed), expected_calls);
    }

    let request = Request::builder()
        .method(Method::POST)
        .uri("/health/ready")
        .body(Body::empty())
        .unwrap();
    let response = call(&router, request).await;
    assert_eq!(response.status(), 405);
    assert_eq!(response.headers()[header::ALLOW], "GET, HEAD");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(calls.load(Ordering::Relaxed), 4);

    let stop = lifecycle.shutdown(
        &SystemClock,
        Shutdown::new(Duration::from_secs(2), Duration::from_secs(5)),
    );
    tokio::pin!(stop);
    assert!(futures_util::poll!(&mut stop).is_pending());
    ready.store(true, Ordering::Relaxed);
    let response = fetch(&router, "/health/ready").await;
    assert_eq!(response.status(), 503);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(calls.load(Ordering::Relaxed), 4);

    assert_eq!(stop.await.unwrap(), DrainOutcome::Drained);
}

#[tokio::test]
async fn without_health_leaves_all_three_paths_to_routes_and_the_fallback() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new()
        .route("/health/ready", get(|| async { "ready" }))
        .fallback(|| async { "fallback" });
    let calls = Arc::new(AtomicUsize::new(0));
    for disable_first in [true, false] {
        let count = calls.clone();
        let check = move || {
            count.fetch_add(1, Ordering::Relaxed);

            false
        };

        let http = Http::new(routes.clone());
        let http = if disable_first {
            http.without_health().ready_when(check)
        } else {
            http.ready_when(check).without_health()
        };

        let router = http.into_router(lifecycle.handle());

        assert_eq!(fetch(&router, "/health/ready").await.body(), "ready");
        assert_eq!(fetch(&router, "/health/live").await.body(), "fallback");
        let response = send(&router, "/health/startup", Body::empty()).await;
        assert_eq!(response.body(), "fallback");
        assert_eq!(calls.load(Ordering::Relaxed), 0);
    }
}

#[tokio::test]
async fn without_health_keeps_local_checks_and_admission() {
    let lifecycle = Lifecycle::new();
    let routes = Router::new().fallback(|| async { "fallback" });
    let service = Http::new(routes).without_health();
    let router = service.into_router(lifecycle.handle());
    assert_eq!(fetch(&router, "/health/live").await.status(), 503);

    let router = Http::new(Router::new())
        .local_only()
        .without_health()
        .into_router(lifecycle.handle());
    assert_eq!(fetch(&router, "/health/live").await.status(), 403);
}

#[tokio::test]
async fn a_later_readiness_check_replaces_an_earlier_one() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let calls = Arc::new(AtomicUsize::new(0));
    let check_calls = Arc::clone(&calls);
    let later_calls = Arc::new(AtomicUsize::new(0));
    let later_check_calls = Arc::clone(&later_calls);
    let router = Http::new(Router::new())
        .ready_when(move || {
            check_calls.fetch_add(1, Ordering::Relaxed);

            false
        })
        .ready_when(move || {
            later_check_calls.fetch_add(1, Ordering::Relaxed);

            true
        })
        .into_router(lifecycle.handle());

    let response = fetch(&router, "/health/ready").await;
    assert_eq!(response.status(), 200);
    assert_eq!(later_calls.load(Ordering::Relaxed), 1);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(calls.load(Ordering::Relaxed), 0);
}
