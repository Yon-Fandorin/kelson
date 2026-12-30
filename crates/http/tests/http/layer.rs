use axum::{
    Extension, Router,
    body::Body,
    http::{Request, StatusCode, header},
    middleware::{Next, from_fn},
    routing::get,
};
use kelson_http::{Http, lifecycle::Lifecycle};

use super::support::call;

#[tokio::test]
async fn the_last_layer_runs_first_on_routes_probes_and_misses() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route("/", get(|| async { "ok" }));
    let deny = from_fn(
        |Extension(reason): Extension<&'static str>, _: Request<Body>, _: Next| async move {
            (StatusCode::BAD_REQUEST, reason.repeat(100))
        },
    );

    let router = Http::new(routes)
        .layer(deny)
        .layer(Extension("denied"))
        .into_router(lifecycle.handle());

    for path in ["/", "/health/live", "/missing"] {
        let request = Request::get(path)
            .header(header::ACCEPT_ENCODING, "gzip")
            .body(Body::empty())
            .unwrap();
        let response = call(&router, request).await;
        assert_eq!(response.status(), 400, "{path}");
        assert_eq!(response.body(), "denied".repeat(100).as_bytes(), "{path}");
        assert!(!response.headers().contains_key("x-request-id"));
        assert!(!response.headers().contains_key(header::CONTENT_LANGUAGE));
        assert!(!response.headers().contains_key(header::CONTENT_ENCODING));
    }
}
