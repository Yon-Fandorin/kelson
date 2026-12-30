use std::{
    collections::BTreeMap,
    mem,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Path,
    http::{Request, StatusCode},
    routing::{any, get},
};
use kelson_http::{Http, lifecycle::Lifecycle};
use tower::ServiceExt;
use tracing::{span, subscriber::set_default};
use tracing_subscriber::{
    Layer, Registry,
    layer::{Context, SubscriberExt},
};

use super::support::{BodyUse, Fields};

#[cfg(feature = "opentelemetry")]
#[tokio::test]
async fn the_request_span_starts_under_the_incoming_trace() {
    use std::sync::mpsc;

    use opentelemetry::{Context as TraceContext, trace::TraceContextExt};

    // Sends the trace ID that is current when a request span is created, which is
    // what an exporting layer takes as the parent of that span.
    struct RequestSpanTraces(mpsc::Sender<String>);

    impl Layer<Registry> for RequestSpanTraces {
        fn on_new_span(&self, span: &span::Attributes<'_>, _: &span::Id, _: Context<'_, Registry>) {
            if span.metadata().name() == "http.request" {
                let current = TraceContext::current();
                let trace = current.span().span_context().trace_id();
                self.0.send(trace.to_string()).unwrap();
            }
        }
    }

    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route("/", get(|| async { "ok" }));
    let router = Http::new(routes).into_router(lifecycle.handle());
    let trace = "0123456789abcdef0123456789abcdef";
    let request = Request::get("/")
        .header("traceparent", format!("00-{trace}-0123456789abcdef-01"))
        .body(Body::empty())
        .unwrap();

    let (seen, observed) = mpsc::channel();
    let _guard = set_default(Registry::default().with(RequestSpanTraces(seen)));
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), 200);
    assert_eq!(observed.try_iter().collect::<Vec<_>>(), [trace]);
}

#[tokio::test]
async fn the_span_and_error_share_a_trace_id() {
    use kelson_error::{Renderer, ResponseField};

    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(Router::new())
        .renderer(Renderer::new().include([ResponseField::TraceId]))
        .into_router(lifecycle.handle());
    let spans = RequestSpanFields::default();
    let _guard = set_default(Registry::default().with(spans.clone()));
    let trace = "0123456789abcdef0123456789abcdef";
    let request = Request::get("/missing")
        .header("traceparent", format!("00-{trace}-0123456789abcdef-01"))
        .header("x-request-id", "client")
        .body(Body::empty())
        .unwrap();

    let response = router.oneshot(request).await.unwrap();
    assert_eq!(response.headers()["x-request-id"], "client");
    let body = to_bytes(response.into_body(), 4096).await.unwrap();
    let error: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let fields = spans.take();
    let id = &fields["trace_id"];
    assert_eq!(error["trace_id"], *id);
    assert_eq!(id.len(), 32);
    assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(id == trace, cfg!(feature = "opentelemetry"));
}

#[tokio::test]
async fn request_spans_are_named_by_method_and_route() {
    let spans = RequestSpanFields::default();
    let _guard = set_default(Registry::default().with(spans.clone()));
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let user = || get(|Path(_): Path<String>| async { "ok" });
    let routes = Router::new()
        .route("/users/{id}", user())
        .route("/any", any(|| async { "ok" }))
        .nest(
            "/api",
            Router::new()
                .route("/users/{id}", user())
                .fallback(|| async { StatusCode::NOT_FOUND }),
        )
        .nest_service("/files", Router::new().route("/{name}", user()))
        .fallback(|| async { StatusCode::NOT_FOUND });
    let router = Http::new(routes).into_router(lifecycle.handle());

    for (method, path, name, recorded_method, original, route) in [
        (
            "GET",
            "/users/private",
            "GET /users/{id}",
            "GET",
            None,
            Some("/users/{id}"),
        ),
        (
            "HEAD",
            "/users/private",
            "HEAD /users/{id}",
            "HEAD",
            None,
            Some("/users/{id}"),
        ),
        // The path matches, so the refused method still has a route.
        (
            "POST",
            "/users/private",
            "POST /users/{id}",
            "POST",
            None,
            Some("/users/{id}"),
        ),
        ("QUERY", "/any", "QUERY /any", "QUERY", None, Some("/any")),
        (
            "GET",
            "/api/users/private",
            "GET /api/users/{id}",
            "GET",
            None,
            Some("/api/users/{id}"),
        ),
        ("GET", "/private", "GET", "GET", None, None),
        ("GET", "/api/private", "GET", "GET", None, None),
        ("GET", "/files/private", "GET", "GET", None, None),
        ("GET", "/health/live", "GET", "GET", None, None),
        (
            "PROPFIND",
            "/users/private",
            "HTTP /users/{id}",
            "_OTHER",
            Some("PROPFIND"),
            Some("/users/{id}"),
        ),
        // Methods are case sensitive.
        ("get", "/private", "HTTP", "_OTHER", Some("get"), None),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        router.clone().oneshot(request).await.unwrap();

        let case = format!("{method} {path}");
        let mut fields = spans.take();
        assert_eq!(fields.remove("otel.name").as_deref(), Some(name), "{case}");
        assert_eq!(fields["http.request.method"], recorded_method, "{case}");
        let recorded = |field| fields.get(field).map(String::as_str);
        assert_eq!(recorded("http.request.method_original"), original, "{case}");
        assert_eq!(recorded("http.route"), route, "{case}");
    }
}

#[tokio::test]
async fn request_spans_fail_on_server_errors_only() {
    let spans = RequestSpanFields::default();
    let _guard = set_default(Registry::default().with(spans.clone()));
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new()
        .route(
            "/status/{status}",
            get(|Path(status): Path<u16>| async move { StatusCode::from_u16(status).unwrap() }),
        )
        .route(
            "/panic",
            get(|| async {
                panic!("private panic");
            }),
        )
        // The service replaces this plain 400. Dropping its body panics, so the fallback answers.
        .route(
            "/fallback",
            get(|| async { (StatusCode::BAD_REQUEST, BodyUse::default().body()) }),
        );
    let router = Http::new(routes).into_router(lifecycle.handle());

    for (path, status, failed) in [
        ("/status/200", 200, false),
        ("/status/302", 302, false),
        ("/status/404", 404, false),
        ("/status/429", 429, false),
        ("/status/500", 500, true),
        ("/status/503", 503, true),
        ("/panic", 500, true),
        ("/fallback", 500, true),
    ] {
        let request = Request::get(path).body(Body::empty()).unwrap();
        router.clone().oneshot(request).await.unwrap();

        let fields = spans.take();
        assert_eq!(fields["http.response.status_code"], status.to_string());
        assert_eq!(
            fields.get("otel.status_code").map(String::as_str),
            failed.then_some("ERROR"),
            "{path}"
        );
        assert_eq!(
            fields.get("error.type").cloned(),
            failed.then(|| status.to_string()),
            "{path}"
        );
    }
}

// Keeps the fields of the request spans, as created and as recorded later.
#[derive(Clone, Default)]
struct RequestSpanFields(Arc<Mutex<BTreeMap<&'static str, String>>>);

impl RequestSpanFields {
    fn take(&self) -> BTreeMap<&'static str, String> {
        mem::take(&mut self.0.lock().unwrap())
    }
}

impl Layer<Registry> for RequestSpanFields {
    fn on_new_span(&self, span: &span::Attributes<'_>, _: &span::Id, _: Context<'_, Registry>) {
        if span.metadata().name() == "http.request" {
            span.record(&mut Fields(&mut self.0.lock().unwrap()));
        }
    }

    fn on_record(&self, id: &span::Id, values: &span::Record<'_>, context: Context<'_, Registry>) {
        if context.span(id).unwrap().name() == "http.request" {
            values.record(&mut Fields(&mut self.0.lock().unwrap()));
        }
    }
}
