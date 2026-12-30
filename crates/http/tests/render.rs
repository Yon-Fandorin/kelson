//! Verifies a process-wide renderer shared by domain errors and plain axum rejections.

#![cfg(test)]

use std::time::Duration;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, header},
    response::Response,
    routing::{get, post},
};
use kelson_error::{
    Error, Kind, Renderer, ResponseField, builtin, init_http_renderer, testkit::assert_problem,
};
use kelson_http::{Http, i18n::Languages, lifecycle::Lifecycle};
use serde_json::Value;
use tower::ServiceExt;

mod text {
    kelson_i18n::texts!("tests/locales", ["en", "ko"]);
}

#[tokio::test]
async fn localized_problems_carry_the_request_trace_and_actual_language() {
    init_http_renderer(
        Renderer::new()
            .with_catalog(text::all())
            .include([ResponseField::TraceId, ResponseField::Status]),
    )
    .unwrap();

    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new()
        .route(
            "/busy",
            get(|| async {
                Error::new(Kind::ResourceExhausted, "store.busy")
                    .with_status(429)
                    .with_retry_after(Duration::from_millis(1200))
            }),
        )
        .route(
            "/closed",
            get(|| async { Error::new(Kind::NotFound, "store.closed") }),
        )
        .route("/parse", post(|_: axum::Json<u32>| async { "ok" }));
    let english_only = Http::new(routes.clone()).into_router(lifecycle.handle());
    let request = Request::builder()
        .uri("/closed")
        .header(header::ACCEPT_LANGUAGE, "ko")
        .body(Body::empty())
        .unwrap();
    let response = english_only.oneshot(request).await.unwrap();
    assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "en");

    let router = Http::new(routes)
        .languages(Languages::new(["en", "ko"]).unwrap())
        .into_router(lifecycle.handle());
    let trace = "0123456789abcdef0123456789abcdef";

    for (method, path, accept, status, code, language, detail) in [
        (
            "GET",
            "/busy",
            Some("en;q=0.1, ko-KR"),
            429,
            "store.busy",
            "ko",
            "잠시 후 다시 시도하세요.",
        ),
        (
            "POST",
            "/parse",
            Some("en;q=0.1, ko-KR"),
            422,
            builtin::INVALID_REQUEST.as_str(),
            "ko",
            "요청 형식이 올바르지 않습니다.",
        ),
        (
            "GET",
            "/closed",
            Some("en;q=0.1, ko-KR"),
            404,
            "store.closed",
            "en",
            "Closed for the day.",
        ),
        // Without the header the catalog still answers, in the default language.
        (
            "POST",
            "/parse",
            None,
            422,
            builtin::INVALID_REQUEST.as_str(),
            "en",
            "The request is malformed.",
        ),
        (
            "GET",
            "/closed",
            None,
            404,
            "store.closed",
            "en",
            "Closed for the day.",
        ),
    ] {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("traceparent", format!("00-{trace}-0123456789abcdef-01"))
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(accept) = accept {
            request = request.header(header::ACCEPT_LANGUAGE, accept);
        }

        let request = request.body(Body::from(r#""private""#)).unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        let case = format!("{method} {path} {accept:?}");
        assert_eq!(response.status(), status, "{case}");
        let (parts, body) = response.into_parts();
        let bytes = to_bytes(body, 4096).await.unwrap();
        let problem: Value = serde_json::from_slice(&bytes).unwrap();

        if cfg!(feature = "opentelemetry") {
            assert_eq!(problem["trace_id"], trace, "{case}");
        } else {
            let generated = parts.headers["x-request-id"].to_str().unwrap();
            assert_ne!(generated, trace, "{case}");
            assert_eq!(problem["trace_id"], generated, "{case}");
        }

        assert_eq!(problem["status"], status, "{case}");
        assert_eq!(parts.headers[header::CONTENT_LANGUAGE], language, "{case}");
        assert_eq!(parts.headers[header::CACHE_CONTROL], "no-store", "{case}");
        assert!(
            parts
                .headers
                .get_all(header::VARY)
                .iter()
                .any(|value| value == "Accept-Language"),
            "{case}"
        );
        assert_eq!(problem["detail"], detail, "{case}");
        if path == "/busy" {
            assert_eq!(parts.headers[header::RETRY_AFTER], "2");
        }

        assert_problem(&Response::from_parts(parts, bytes), code);
    }
}
