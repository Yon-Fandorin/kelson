use std::panic;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
    routing::get,
};
use kelson_error::{Error, Kind, Renderer, builtin, init_http_renderer};
use kelson_http::{Http, lifecycle::Lifecycle};
use serde_json::{Value, json};
use tower::ServiceExt;
use tracing::subscriber::set_default;
use tracing_subscriber::{Registry, layer::SubscriberExt};

use super::{chain, reports::Reports};

#[tokio::test]
async fn only_the_returned_error_is_reported_even_after_a_body_panic() {
    let reports = Reports::default();
    let _guard = set_default(Registry::default().with(reports.clone()));
    let noted = reports.clone();
    // The renderer panics on purpose for three kinds of error.
    init_http_renderer(Renderer::new().with_body(move |error| {
        if error.code == "store.broken" {
            panic!("renderer failure");
        }

        // The renderer's panic payload panics twice more when dropped; the
        // default renderer must still supply the 500 before it is dropped.
        if error.code == builtin::INVALID_REQUEST.as_str() {
            panic::panic_any(Noted(noted.clone()));
        }

        // Fails only with a trace ID, that is, with the request context. The
        // 500 shows that the error is not rendered again without the context.
        if error.code == "store.context" && error.trace_id.is_some() {
            panic!("renderer failure with the request context");
        }

        json!({"failure":error.code,"trace":error.trace_id})
    }))
    .unwrap();

    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new()
        .route("/reject", get(|| async { StatusCode::BAD_REQUEST }))
        .route(
            "/broken",
            get(|| async { Error::new(Kind::NotFound, "store.broken") }),
        )
        .route(
            "/context",
            get(|| async { Error::new(Kind::NotFound, "store.context") }),
        )
        .route(
            "/missing",
            get(|| async { Error::new(Kind::NotFound, "store.missing") }),
        );
    let router = Http::new(routes).into_router(lifecycle.handle());

    // Plain rejections are converted after the handler returns. If the
    // custom renderer fails there, the default renderer supplies the 500.
    let failed = router
        .clone()
        .oneshot(
            Request::get("/reject")
                .header(header::ACCEPT_LANGUAGE, "ko")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(failed.status(), 500);
    assert_eq!(
        failed.headers()[header::CONTENT_TYPE],
        "application/problem+json"
    );
    assert_eq!(failed.headers()[header::CONTENT_LANGUAGE], "en");
    assert_eq!(failed.headers()[header::CACHE_CONTROL], "no-store");
    assert!(
        failed
            .headers()
            .get_all(header::VARY)
            .iter()
            .any(|value| value == "Accept-Language")
    );

    let body = to_bytes(failed.into_body(), 4096).await.unwrap();
    let problem: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(problem["code"], builtin::INTERNAL.as_str());
    assert_eq!(
        reports.0.lock().unwrap().drain(..).collect::<Vec<_>>(),
        [builtin::INTERNAL.as_str(), "payload dropped"]
    );

    for (path, status, code) in [
        ("/broken", 500, builtin::INTERNAL.as_str()),
        ("/context", 500, builtin::INTERNAL.as_str()),
        ("/missing", 404, "store.missing"),
        ("/other", 404, "kelson.not_found"),
    ] {
        let response = router
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{path}");
        assert_eq!(
            response.headers()["content-type"],
            "application/json",
            "{path}"
        );

        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["failure"], code, "{path}");
        assert_eq!(value["trace"].as_str().unwrap().len(), 32, "{path}");
        assert_eq!(
            reports.0.lock().unwrap().drain(..).collect::<Vec<_>>(),
            [code],
            "{path}"
        );
    }
}

// A panic payload that notes its drop in the reports, then panics with a
// payload that panics again.
struct Noted(Reports);

impl Drop for Noted {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().push("payload dropped".to_owned());
        panic::panic_any(chain::Chain(1));
    }
}
