use super::{assertions::messages, collector::capture, support::json_event};

#[test]
fn app_layers_filter_apart_from_exported_logs_and_spans() {
    // The probe checks what the layers received.
    let data = capture("app-layers");

    // The exporter groups records by target, so their order across targets varies.
    let mut records = messages(&data);
    records.sort_unstable();
    assert_eq!(records, ["inside query", "inside vault", "ready", "token"]);
    let mut spans: Vec<_> = data.spans.iter().map(|span| span.name.as_str()).collect();
    spans.sort_unstable();
    assert_eq!(spans, ["query", "vault"]);
}

#[test]
fn a_layer_panic_midway_through_an_event_leaves_standard_error_whole_with_export() {
    let data = capture("app-layer-panic");

    assert_eq!(data.stderr.lines().count(), 1, "{}", data.stderr);
    json_event(&data.stderr, "careful");
    assert!(!data.stderr.contains("4111"), "{}", data.stderr);
    assert_eq!(messages(&data), ["careful"]);
}
