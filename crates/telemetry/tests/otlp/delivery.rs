//! Checks HTTP export failures, recovery and the response deadline.

use super::{assertions::messages, collector::capture, support::json_event};

#[test]
fn report_an_outage_once_and_resume_after_recovery() {
    let data = capture("recovery");
    assert!(data.spans.is_empty());
    // The collector refuses two batches in a row, which is one failure to report.
    for (message, level) in [
        ("OTLP HTTP export failed", "WARN"),
        ("OTLP HTTP export recovered", "INFO"),
    ] {
        assert_eq!(data.stderr.matches(message).count(), 1, "{message}");
        let event = json_event(&data.stderr, message);
        assert_eq!(event["level"], level, "{message}");
        assert_eq!(event["target"], "kelson::telemetry::export", "{message}");
        assert_eq!(event["fields"]["signal"], "logs", "{message}");
    }

    // The status tells a refused request from a collector that did not answer.
    let failure = json_event(&data.stderr, "OTLP HTTP export failed");
    assert_eq!(failure["fields"]["status"], 307);
    assert_eq!(
        messages(&data),
        ["first batch", "second batch", "next batch"]
    );
}

#[test]
fn a_truncated_refusal_keeps_its_status_and_is_not_retried() {
    let data = capture("truncated-refusal");
    let failure = json_event(&data.stderr, "OTLP HTTP export failed");
    assert_eq!(failure["fields"]["status"], 401);
    assert_eq!(messages(&data), ["one batch"]);
}

#[test]
fn deadline_covers_the_entire_response_body() {
    let data = capture("slow");
    assert!(data.spans.is_empty());
    // A response that never completes is not reported as an answer.
    let failure = json_event(&data.stderr, "OTLP HTTP export failed");
    assert!(failure["fields"].get("status").is_none(), "{failure}");
    assert!(data.stderr.contains("OTLP HTTP export recovered"));
    assert_eq!(messages(&data), ["first batch", "next batch"]);
}
