//! The spans, metrics and logs that reach the collector.

use std::{env, fs, path::Path};

use opentelemetry_proto::tonic::{common::v1::any_value::Value, trace::v1::status::StatusCode};
use tokio::runtime::Builder;

use super::{
    assertions::{assert_signals, messages},
    collector::capture,
    command::PROBE,
    probe::{REMOTE_SPAN, REMOTE_TRACE, emit, finish},
};

#[test]
fn export_to_local_collector() {
    if let Ok(case) = env::var(PROBE)
        && Path::new("origin").is_file()
    {
        let origin = fs::read_to_string("origin").unwrap();
        let runtime = Builder::new_current_thread().build().unwrap();
        runtime.block_on(async { emit(&case, &origin) });
        finish();

        return;
    }

    // This case keeps the default ratio, which samples every root trace.
    let sampled = capture("sampled");
    assert_signals(&sampled, true);
    assert_eq!(sampled.spans.len(), 2);

    let parent = sampled.spans.iter().find(|s| s.name == "order").unwrap();
    let child = sampled.spans.iter().find(|s| s.name == "charge").unwrap();
    assert!(!parent.trace_id.is_empty());
    assert!(!parent.span_id.is_empty());
    assert_eq!(child.trace_id, parent.trace_id);
    assert_eq!(child.parent_span_id, parent.span_id);
    assert!(child.status.as_ref().is_none_or(|status| status.code == 0));

    for log in &sampled.logs {
        assert_eq!(log.trace_id, child.trace_id);
        assert_eq!(log.span_id, child.span_id);
    }

    assert!(sampled.spans.iter().all(|s| s.events.is_empty()));

    let unsampled = capture("unsampled");
    assert_signals(&unsampled, false);
    assert!(unsampled.spans.is_empty());
}

#[test]
fn remote_parents_decide_sampling() {
    // Each ratio would decide the opposite way for a root span.
    let sampled = capture("sampled-remote-parent");
    let [span] = sampled.spans.as_slice() else {
        panic!(
            "expected the child of the sampled parent, got {:?}",
            sampled.spans
        );
    };

    assert_eq!(span.trace_id, REMOTE_TRACE);
    assert_eq!(span.parent_span_id, REMOTE_SPAN);

    let unsampled = capture("unsampled-remote-parent");
    assert!(unsampled.spans.is_empty(), "{:?}", unsampled.spans);
}

#[test]
fn export_request_spans_by_method_and_route() {
    let data = capture("http-requests");

    let mut spans: Vec<_> = data
        .spans
        .iter()
        .filter(|span| span.name != "build")
        .map(|span| {
            let status = span.status.as_ref().map_or(StatusCode::Unset, |s| s.code());

            (span.name.as_str(), status)
        })
        .collect();
    spans.sort_unstable_by_key(|(name, _)| *name);
    assert_eq!(
        spans,
        [
            ("GET", StatusCode::Unset),
            ("GET /orders/{id}", StatusCode::Unset),
            ("GET /reports/{id}", StatusCode::Error),
            ("HTTP /orders/{id}", StatusCode::Unset),
        ]
    );

    // Returns the exported values of one attribute, each with the name of its span.
    let values_of = |key: &str| {
        let mut values: Vec<_> = data
            .spans
            .iter()
            .flat_map(|span| {
                span.attributes
                    .iter()
                    .filter(|attribute| attribute.key == key)
                    .map(|attribute| {
                        let value = attribute.value.as_ref().and_then(|v| v.value.as_ref());

                        (span.name.as_str(), value)
                    })
            })
            .collect();
        values.sort_unstable_by_key(|(name, _)| *name);

        values
    };

    // The HTTP conventions make the status code an integer.
    assert_eq!(
        values_of("http.response.status_code"),
        [
            ("GET", Some(&Value::IntValue(404))),
            ("GET /orders/{id}", Some(&Value::IntValue(200))),
            ("GET /reports/{id}", Some(&Value::IntValue(503))),
            ("HTTP /orders/{id}", Some(&Value::IntValue(405))),
        ]
    );

    // Only the span of the 5xx has `error.type`, which holds the status code as a string.
    let unavailable = Value::StringValue("503".to_owned());
    assert_eq!(
        values_of("error.type"),
        [("GET /reports/{id}", Some(&unavailable))]
    );

    // The trace layer consumes the `otel.*` fields, so none is exported as an attribute.
    for span in &data.spans {
        assert!(
            span.attributes.iter().all(|a| !a.key.starts_with("otel.")),
            "{span:?}"
        );
    }
}

#[test]
fn documented_transport_targets_are_not_exported() {
    let data = capture("transport-targets");

    // A name that only starts like a listed target belongs to the application.
    assert_eq!(messages(&data), ["from tokio_jobs"]);
    // The lines come from nine listed targets, a descendant of each and the application target.
    let local = data
        .stderr
        .lines()
        .filter(|line| line.contains(r#""message":"from "#))
        .count();
    assert_eq!(local, 19, "{}", data.stderr);
}
