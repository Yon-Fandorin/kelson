//! Checks spans, logs and response metrics during thread teardown.

use super::{assertions::response_counts, collector::capture};

#[test]
fn teardown_after_tracing_does_not_abort() {
    let data = capture("teardown");
    assert_eq!(data.spans.len(), 2);
    assert!(data.spans.iter().any(|span| span.name == "work"));
    assert!(data.spans.iter().any(|span| span.name == "remote worker"));
    assert!(data.stderr.contains("alive"));
    assert!(data.stderr.contains("logging resumed"));
    assert!(!data.stderr.contains("thread exit"));
    assert_eq!(data.metrics.len(), 1);
    assert_eq!(
        response_counts(&data.metrics[0]),
        [("kelson.not_found", "not_found", "http", 2)]
    );
}
