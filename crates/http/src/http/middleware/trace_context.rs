use axum::http::{HeaderMap, HeaderValue};
use opentelemetry::{Context, propagation::TextMapPropagator, trace::TraceContextExt};
use opentelemetry_http::HeaderExtractor;
use opentelemetry_sdk::propagation::{BaggagePropagator, TraceContextPropagator};

// Returns the trace context and baggage carried by `headers`.
//
// The SDK extractor reads a single value. The two list fields can
// span multiple lines, while an ambiguous parent starts a new trace.
pub fn parent(headers: &HeaderMap) -> Context {
    let mut selected = HeaderMap::new();
    for name in ["traceparent", "tracestate", "baggage"] {
        let mut values = headers.get_all(name).iter();
        let Some(first) = values.next() else {
            continue;
        };

        if values.next().is_none() {
            selected.insert(name, first.clone());
        } else if name != "traceparent" {
            let joined = headers
                .get_all(name)
                .iter()
                .filter_map(|value| value.to_str().ok())
                .collect::<Vec<_>>()
                .join(",");
            if let Ok(value) = HeaderValue::from_str(&joined) {
                selected.insert(name, value);
            }
        }
    }

    let extractor = HeaderExtractor(&selected);
    let parent = TraceContextPropagator::new().extract_with_context(&Context::new(), &extractor);

    BaggagePropagator::new().extract_with_context(&parent, &extractor)
}

// Returns the current span's trace ID if its context is valid.
pub fn current_id() -> Option<String> {
    let current = Context::current();
    let span = current.span();
    let context = span.span_context();

    context.is_valid().then(|| context.trace_id().to_string())
}
