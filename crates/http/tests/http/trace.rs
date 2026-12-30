use std::sync::mpsc;

use axum::{Router, routing::get};
#[cfg(feature = "opentelemetry")]
use axum::{body::Body, http::Request};
use kelson_http::{Http, lifecycle::Lifecycle};
#[cfg(feature = "opentelemetry")]
use opentelemetry::{Context as TraceContext, baggage::BaggageExt, trace::TraceContextExt};
use tracing::{Instrument, field, span, subscriber::set_default};
use tracing_subscriber::{
    Layer, Registry,
    filter::LevelFilter,
    layer::{Context, SubscriberExt},
};

use super::support;

#[tokio::test]
async fn filtering_the_request_span_does_not_update_its_parent() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route("/", get(|| async { "ok" }));
    let router = Http::new(routes).into_router(lifecycle.handle());

    let (tx, rx) = mpsc::channel();
    let subscriber = Registry::default()
        .with(RecordedSpans(tx))
        .with(LevelFilter::WARN);
    let _guard = set_default(subscriber);
    let parent = tracing::warn_span!(
        "parent",
        trace_id = field::Empty,
        http.response.status_code = field::Empty,
    );
    parent.record("trace_id", "original");
    assert_eq!(rx.try_recv().unwrap(), "parent");

    let response = support::fetch(&router, "/").instrument(parent).await;
    assert_eq!(response.status(), 200);
    assert_eq!(rx.try_iter().count(), 0);
}

#[cfg(feature = "opentelemetry")]
#[tokio::test]
async fn repeated_trace_headers_reach_the_handler() {
    use tokio::task::yield_now;

    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route(
        "/",
        get(|| async {
            // The context has to survive a suspension of the handler.
            yield_now().await;
            let current = TraceContext::current();
            let state = current.span().span_context().trace_state().clone();
            let baggage = |key: &str| current.baggage().get(key).map(|value| value.as_str());

            format!(
                "{:?} {:?} {:?} {:?}",
                state.get("first"),
                state.get("test"),
                baggage("first"),
                baggage("test"),
            )
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());
    let request = Request::get("/")
        .header(
            "traceparent",
            "00-0123456789abcdef0123456789abcdef-0123456789abcdef-01",
        )
        .header("tracestate", "first=one")
        .header("tracestate", "test=xyz")
        .header("baggage", "first=one")
        .header("baggage", "test=abc")
        .body(Body::empty())
        .unwrap();

    let response = support::call(&router, request).await;
    assert_eq!(
        response.body(),
        r#"Some("one") Some("xyz") Some("one") Some("abc")"#
    );
    assert!(TraceContext::current().baggage().is_empty());
}

#[cfg(feature = "opentelemetry")]
#[tokio::test]
async fn a_repeated_traceparent_starts_a_new_trace() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route(
        "/",
        get(|| async {
            let current = TraceContext::current();

            current.span().span_context().is_valid().to_string()
        }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());
    let parents = [
        "00-0123456789abcdef0123456789abcdef-0123456789abcdef-01",
        "00-fedcba9876543210fedcba9876543210-fedcba9876543210-01",
    ];

    // Each value alone shows that the two lines are refused only together.
    for (lines, continued) in [
        (&parents[..1], "true"),
        (&parents[1..], "true"),
        (&parents[..], "false"),
    ] {
        let mut request = Request::get("/");
        for &parent in lines {
            request = request.header("traceparent", parent);
        }

        let response = support::call(&router, request.body(Body::empty()).unwrap()).await;
        assert_eq!(response.body(), continued, "{lines:?}");
    }
}

struct RecordedSpans(mpsc::Sender<&'static str>);

impl Layer<Registry> for RecordedSpans {
    fn on_record(&self, id: &span::Id, _: &span::Record<'_>, ctx: Context<'_, Registry>) {
        self.0.send(ctx.span(id).unwrap().name()).unwrap();
    }
}
