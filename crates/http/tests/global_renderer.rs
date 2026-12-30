//! `Http` beside a process-wide renderer. A separate test binary, because the renderer is set
//! once per process.

#![cfg(test)]

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, header},
    routing::get,
};
use kelson_error::{Error, Kind, Renderer, ResponseField, init_http_renderer};
use kelson_http::{Http, lifecycle::Lifecycle};
use serde_json::{Value, json};
use tower::ServiceExt;

mod text {
    kelson_http::i18n::texts!("tests/locales", ["en", "ko"]);
}

#[tokio::test]
async fn the_global_renderer_serves_an_http_without_its_own() {
    init_http_renderer(Renderer::new().include([ResponseField::Status])).unwrap();
    let routes = Router::new().route(
        "/busy",
        get(|| async { Error::new(Kind::ResourceExhausted, "store.busy") }),
    );
    let translated = "잠시 후 다시 시도하세요.";

    for (http, body) in [
        (
            Http::new(routes.clone()).texts(text::all()),
            json!({ "code": "store.busy", "detail": translated, "status": 429 }),
        ),
        (
            Http::new(routes)
                .texts(text::all())
                .renderer(Renderer::new()),
            json!({ "code": "store.busy", "detail": translated }),
        ),
    ] {
        let mut lifecycle = Lifecycle::new();
        lifecycle.mark_ready();
        let request = Request::get("/busy")
            .header(header::ACCEPT_LANGUAGE, "ko")
            .body(Body::empty())
            .unwrap();

        let router = http.into_router(lifecycle.handle());
        let response = router.oneshot(request).await.unwrap();

        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), body);
    }
}
