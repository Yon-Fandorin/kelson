use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    http::{HeaderValue, Request, StatusCode, header},
    response::Response,
    routing::get,
};
use kelson_error::builtin;
use kelson_http::{Http, lifecycle::Lifecycle};
use tower::ServiceExt;
use tracing::subscriber::set_default;
use tracing_subscriber::{Registry, layer::SubscriberExt};

use super::{
    headers::{
        HEADER_MAP_CAPACITY, NEARLY_FULL_NAMES, ORIGINAL_BODY, assert_known_request_id,
        assert_saturation_problem, fill_headers, limit_headers,
    },
    reports::Reports,
    support::BodyUse,
};

#[tokio::test]
async fn an_over_limit_response_drops_its_body_inside_recovery() {
    let body_use = BodyUse::default();
    let mut prepared = Response::new(body_use.body());
    let headers = prepared.headers_mut();
    *headers = limit_headers(HEADER_MAP_CAPACITY, NEARLY_FULL_NAMES);
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("2"));
    assert_eq!(headers.keys_len(), NEARLY_FULL_NAMES + 1);

    let (response, codes) = call_reporting(prepared).await;
    body_use.assert_dropped_unread();
    assert_saturation_problem(&response);
    assert_known_request_id(&response);
    assert_eq!(codes, [builtin::INTERNAL.as_str()]);
}

#[tokio::test]
async fn an_over_limit_plain_error_reports_only_internal() {
    let mut prepared = Response::new(Body::from(ORIGINAL_BODY));
    *prepared.status_mut() = StatusCode::BAD_REQUEST;
    fill_headers(prepared.headers_mut());

    let (response, codes) = call_reporting(prepared).await;
    assert_saturation_problem(&response);
    assert_known_request_id(&response);
    assert_eq!(codes, [builtin::INTERNAL.as_str()]);
}

#[tokio::test]
async fn plain_body_drop_reports_only_internal() {
    let body_use = BodyUse::default();
    let mut prepared = Response::new(body_use.body());
    *prepared.status_mut() = StatusCode::BAD_REQUEST;

    let (response, codes) = call_reporting(prepared).await;
    body_use.assert_dropped_unread();
    assert_saturation_problem(&response);
    assert_known_request_id(&response);
    assert_eq!(codes, [builtin::INTERNAL.as_str()]);
}

#[tokio::test]
async fn a_kept_application_error_is_not_reported() {
    let mut prepared = Response::new(Body::from(ORIGINAL_BODY));
    *prepared.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    let json = HeaderValue::from_static("application/json");
    prepared.headers_mut().insert(header::CONTENT_TYPE, json);

    let (response, codes) = call_reporting(prepared).await;
    assert_eq!(response.status(), 422);
    assert_eq!(response.body(), ORIGINAL_BODY);
    assert!(codes.is_empty(), "{codes:?}");
}

// Serves `prepared` once and also returns the error codes reported meanwhile.
async fn call_reporting(prepared: Response) -> (Response<Bytes>, Vec<String>) {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let prepared = Arc::new(Mutex::new(Some(prepared)));
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = Arc::clone(&calls);
    let routes = Router::new().route(
        "/",
        get(move || async move {
            handler_calls.fetch_add(1, Ordering::Relaxed);

            prepared.lock().unwrap().take().unwrap()
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());
    let request = Request::get("/")
        .header("x-request-id", "known-id")
        .body(Body::empty())
        .unwrap();

    let reports = Reports::default();
    let _guard = set_default(Registry::default().with(reports.clone()));
    let response = router.oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    let response = Response::from_parts(parts, to_bytes(body, 65536).await.unwrap());
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    let codes = reports.0.lock().unwrap().clone();

    (response, codes)
}
