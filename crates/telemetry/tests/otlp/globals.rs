use opentelemetry_proto::tonic::metrics::v1::{metric::Data, number_data_point};

use super::{collector::capture, probe::REMOTE_SPAN};

#[test]
fn installed_global_providers_export_beside_tracing_spans() {
    // The probe also checks what `init` and shutdown leave in the globals.
    let data = capture("global");

    let span = |name: &str| data.spans.iter().find(|span| span.name == name).unwrap();
    let [checkout, query, row, standalone] = ["checkout", "query", "row", "standalone"].map(span);
    assert_eq!(query.trace_id, checkout.trace_id);
    assert_eq!(query.parent_span_id, checkout.span_id);
    assert_eq!(row.trace_id, checkout.trace_id);
    assert_eq!(row.parent_span_id, query.span_id);
    assert!(standalone.parent_span_id.is_empty());
    assert_eq!(span("continued").parent_span_id, REMOTE_SPAN);
    assert_eq!(data.spans.len(), 5);

    let calls = data
        .metrics
        .iter()
        .find(|metric| metric.name == "library.calls")
        .unwrap();
    let Some(Data::Sum(sum)) = &calls.data else {
        panic!("expected a sum");
    };

    assert_eq!(
        sum.data_points[0].value,
        Some(number_data_point::Value::AsInt(3))
    );
}

#[test]
fn global_spans_follow_the_sampling_ratio_and_parent() {
    let data = capture("global-unsampled");

    let names: Vec<_> = data.spans.iter().map(|span| span.name.as_str()).collect();
    assert_eq!(names, ["continued"]);
    assert!(
        data.metrics
            .iter()
            .any(|metric| metric.name == "library.calls")
    );
}

#[test]
fn requests_that_libraries_send_continue_the_trace_with_its_baggage() {
    // The probe checks the headers that the request would carry.
    capture("global-request");
}

#[test]
fn installing_keeps_a_propagator_of_the_application() {
    capture("global-own-propagator");
}

#[test]
fn installing_without_a_collector_keeps_the_application_globals() {
    capture("global-without-collector");
}
