//! Sends requests through `kelson-http`, so that the exported spans are the ones it creates.

use std::thread;

use kelson_http::{
    Http,
    axum::{
        Router,
        body::Body,
        http::{Request, StatusCode},
        routing::get,
    },
    lifecycle::Lifecycle,
};
use kelson_telemetry::Config;
use tokio::runtime::Builder;
use tower::ServiceExt;

use super::steps::init;

pub fn send_requests(config: Config) {
    let handle = init(config).unwrap();
    // The probe already runs inside a runtime, so the requests get their own thread.
    thread::spawn(|| {
        let runtime = Builder::new_current_thread().enable_time().build().unwrap();
        runtime.block_on(send());
    })
    .join()
    .unwrap();
    handle.shutdown().unwrap();
}

async fn send() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new()
        .route("/orders/{id}", get(|| async { "ok" }))
        .route(
            "/reports/{id}",
            get(|| async {
                // A child span starts the exported request span before its status is known.
                tracing::info_span!("build").in_scope(|| {});

                StatusCode::SERVICE_UNAVAILABLE
            }),
        );
    let router = Http::new(routes).into_router(lifecycle.handle());

    for (method, path) in [
        ("GET", "/orders/42"),
        ("GET", "/reports/42"),
        ("GET", "/missing/42"),
        ("PROPFIND", "/orders/42"),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        router.clone().oneshot(request).await.unwrap();
    }
}
