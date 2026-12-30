use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use kelson_http::{
    Http,
    axum::{
        Router,
        body::{Body, to_bytes},
        http::Request,
        routing::get,
    },
    lifecycle::Lifecycle,
};
use kelson_telemetry::{
    Config,
    opentelemetry::{
        Context, InstrumentationScope, KeyValue,
        baggage::BaggageExt,
        global,
        metrics::{Meter, MeterProvider, NoopMeterProvider},
        trace::{Span, SpanId, TraceFlags, TraceId, Tracer, noop::NoopTextMapPropagator},
    },
};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use tokio::runtime::Builder;
use tower::ServiceExt;

use super::steps::{REMOTE_SPAN, REMOTE_TRACE, enter_remote_parent, init};

// A meter provider of the application's own that counts the meters taken from it.
#[derive(Clone, Default)]
struct OwnMeters(Arc<AtomicUsize>);

impl MeterProvider for OwnMeters {
    fn meter_with_scope(&self, scope: InstrumentationScope) -> Meter {
        self.0.fetch_add(1, Ordering::Relaxed);

        NoopMeterProvider::new().meter_with_scope(scope)
    }
}

// Records through OpenTelemetry's globals as a library would, inside and around `tracing`
// spans.
pub fn record_through_globals(config: Config) {
    let handle = init(config).unwrap();
    // `init` alone leaves the globals to the application.
    let early = global::tracer("library").start("early");
    assert!(!early.span_context().is_valid());
    handle.install_global();

    let tracer = global::tracer("library");
    tracing::info_span!("checkout").in_scope(|| {
        tracer.in_span("query", |_| {
            tracing::info_span!("row").in_scope(|| {});
        });
    });
    tracer.in_span("standalone", |_| {});
    {
        let _parent = enter_remote_parent(TraceFlags::SAMPLED);
        tracer.in_span("continued", |_| {});
    }

    global::meter("library")
        .u64_counter("library.calls")
        .build()
        .add(3, &[]);

    let pending = Arc::new(7);
    let released = Arc::downgrade(&pending);
    let _gauge = global::meter("library")
        .u64_observable_gauge("library.pending")
        .with_callback(move |observer| observer.observe(*pending, &[]))
        .build();
    handle.shutdown().unwrap();
    // The global meter provider does not keep the callbacks past shutdown.
    assert!(released.upgrade().is_none());

    expect_install_to_leave_the_globals(|| handle.install_global());
}

// Expects a request that a library sends while `kelson-http` serves one to continue the trace
// that came in and to carry its baggage.
pub fn send_from_a_request(config: Config) {
    let handle = init(config).unwrap();
    handle.install_global();
    // The probe already runs inside a runtime, so the request gets its own thread.
    thread::spawn(|| {
        let runtime = Builder::new_current_thread().enable_time().build().unwrap();
        runtime.block_on(serve_a_request());
    })
    .join()
    .unwrap();
    handle.shutdown().unwrap();
}

// Expects `install_global` to keep a propagator that the application set before it.
pub fn install_over_an_own_propagator(config: Config) {
    let handle = init(config).unwrap();
    global::set_text_map_propagator(TraceContextPropagator::new());
    handle.install_global();

    let _baggage = Context::current_with_baggage([KeyValue::new("tenant", "acme")]).attach();
    let headers = tracing::info_span!("charge").in_scope(headers_to_send);
    assert!(headers.contains_key("traceparent"), "{headers:?}");
    assert!(!headers.contains_key("baggage"), "{headers:?}");
    handle.shutdown().unwrap();
}

// Expects `install_global` without a collector to leave the application's globals.
pub fn install_without_a_collector() {
    let handle = init(Config::default()).unwrap();
    expect_install_to_leave_the_globals(|| handle.install_global());
}

async fn serve_a_request() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    // The route answers with the headers that a library would put on a request of its own.
    let routes = Router::new().route(
        "/orders",
        get(|| async { format!("{:?}", headers_to_send()) }),
    );
    let caller = SpanId::from_bytes(REMOTE_SPAN);
    let trace = TraceId::from_bytes(REMOTE_TRACE);
    let request = Request::builder()
        .uri("/orders")
        .header("traceparent", format!("00-{trace}-{caller}-01"))
        .header("baggage", "tenant=acme")
        .body(Body::empty())
        .unwrap();
    let response = Http::new(routes)
        .into_router(lifecycle.handle())
        .oneshot(request)
        .await
        .unwrap();
    let sent = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let sent = String::from_utf8_lossy(&sent);

    assert!(sent.contains(&format!("\"00-{trace}-")), "{sent}");
    // The next service becomes a child of the server span and not of the caller.
    assert!(!sent.contains(&caller.to_string()), "{sent}");
    assert!(sent.contains("\"tenant=acme\""), "{sent}");
}

// Returns what the global propagator puts on a request sent now.
fn headers_to_send() -> HashMap<String, String> {
    let mut headers = HashMap::new();
    global::get_text_map_propagator(|propagator| propagator.inject(&mut headers));

    headers
}

fn expect_install_to_leave_the_globals(install: impl FnOnce()) {
    let own = OwnMeters::default();
    global::set_meter_provider(own.clone());
    // The default, which an install with a collector replaces.
    global::set_text_map_propagator(NoopTextMapPropagator::new());
    install();
    global::meter("library");

    assert_eq!(own.0.load(Ordering::Relaxed), 1);
    assert!(global::get_text_map_propagator(|propagator| {
        propagator.fields().next().is_none()
    }));
}
