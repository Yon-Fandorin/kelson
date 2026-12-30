use opentelemetry_proto::tonic::common::v1::any_value::Value;

use super::{
    assertions::{messages, response_counts},
    collector::capture,
    probe::{REPORTING_WORKERS, REPORTS_PER_WORKER},
};

#[test]
fn count_reports_independently_of_logs_and_sampling() {
    let data = capture("responses");
    assert!(data.spans.is_empty());
    let mut records = messages(&data);
    records.sort_unstable();
    assert_eq!(records, ["bridge", "shop.visible"]);
    let index = messages(&data)
        .iter()
        .position(|message| *message == "shop.visible")
        .unwrap();
    let attributes = &data.logs[index].attributes;
    for key in ["error.code", "error.type"] {
        let attribute = attributes.iter().find(|item| item.key == key).unwrap();
        assert_eq!(
            attribute.value.as_ref().unwrap().value,
            Some(Value::StringValue("shop.visible".to_owned()))
        );
    }

    assert!(data.stderr.contains("shop.visible"));
    assert!(!data.stderr.contains("shop.hidden"));
    assert!(data.stderr.contains("shop.stopped"));

    assert_eq!(data.metrics.len(), 1);
    assert_eq!(
        response_counts(&data.metrics[0]),
        [
            ("shop.hidden", "internal", "http", 1),
            ("shop.hidden", "not_found", "http", 2),
            ("shop.hidden", "not_found", "wire", 1),
            ("shop.hidden", "unavailable", "wire", 2),
            ("shop.visible", "not_found", "http", 1),
        ]
    );
}

#[test]
fn count_only_complete_string_fields_on_native_response_events() {
    let data = capture("fields");
    assert!(data.logs.is_empty());
    assert!(data.stderr.is_empty());
    let request = data.spans.iter().find(|s| s.name == "request").unwrap();
    assert!(request.events.is_empty());
    assert!(
        request
            .status
            .as_ref()
            .is_none_or(|status| status.code == 0)
    );
    assert_eq!(data.metrics.len(), 1);
    assert_eq!(
        response_counts(&data.metrics[0]),
        [
            ("kelson.not_found", "not_found", "http", 1),
            ("shop.missing", "not_found", "wire", 1),
        ]
    );
}

#[test]
fn count_concurrent_reports_across_filter_changes() {
    let data = capture("parallel");
    let visible = data
        .stderr
        .lines()
        .filter(|line| line.contains("kelson.not_found"))
        .count();
    assert_eq!(data.logs.len(), visible);
    assert_eq!(data.metrics.len(), 1);
    assert_eq!(
        response_counts(&data.metrics[0]),
        [(
            "kelson.not_found",
            "not_found",
            "http",
            (REPORTING_WORKERS * REPORTS_PER_WORKER) as i64
        )]
    );
}
