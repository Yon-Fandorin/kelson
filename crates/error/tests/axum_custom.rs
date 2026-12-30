//! The axum integration with a custom body. A separate test binary, because the HTTP renderer is
//! set once per process.

#![cfg(feature = "axum")]

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
    response::IntoResponse,
    routing::get,
};
use kelson_error::{
    __private::with_renderer, Error, HttpRendererAlreadySet, Json, Kind, Path, RenderContext,
    Renderer, init_http_renderer,
};
use serde_json::json;
use tower::ServiceExt;

#[tokio::test]
async fn responds_with_the_custom_body() {
    init_http_renderer(
        Renderer::new()
            .with_body(|error| json!({ "error": error.code, "trace_id": error.trace_id })),
    )
    .unwrap();
    assert_eq!(
        init_http_renderer(Renderer::new()),
        Err(HttpRendererAlreadySet)
    );

    let app = Router::new().route("/orders/{id}", get(|_: Path<u64>| async { "ok" }));
    let request = Request::get("/orders/abc").body(Body::empty()).unwrap();
    let rejected = app.oneshot(request).await.unwrap();
    let missing = Error::new(Kind::NotFound, "order.not_found").into_response();
    // JSON object keys cannot be arrays.
    let broken = Json(BTreeMap::from([([1, 2], 3)])).into_response();
    let context = RenderContext::new().with_trace_id("4bf92f3577b34da6");
    let traced = context
        .scope_http(async {
            Error::from_kind(Kind::Unavailable)
                .with_retry_after(Duration::from_secs(3))
                .into_response()
        })
        .await;

    for (response, status, code, trace_id, retry_after) in [
        (missing, 404, "order.not_found", None, None),
        (rejected, 400, "kelson.invalid_request", None, None),
        (broken, 500, "kelson.internal", None, None),
        (
            traced,
            503,
            "kelson.unavailable",
            Some("4bf92f3577b34da6"),
            Some("3"),
        ),
    ] {
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()["content-type"], "application/json");
        let header = response.headers().get("retry-after");
        assert_eq!(
            header.and_then(|value| value.to_str().ok()),
            retry_after,
            "{code}"
        );
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value, json!({ "error": code, "trace_id": trace_id }));
    }

    // A context with a renderer of its own takes the place of the process-wide one.
    let own = with_renderer(RenderContext::new(), Arc::new(Renderer::new()));
    let inside = own
        .scope_http(async { Error::from_kind(Kind::NotFound).into_response() })
        .await;
    let outside = Error::from_kind(Kind::NotFound).into_http_response(&own);
    for response in [inside, outside] {
        assert_eq!(
            response.headers()["content-type"],
            "application/problem+json"
        );
    }
}
