//! Checks the lifetime of counters and callbacks after handle drop and shutdown.

use opentelemetry_proto::tonic::metrics::v1::{metric::Data, number_data_point};

use super::{
    assertions::{messages, response_counts},
    collector::{ERRORS, capture},
};

#[test]
fn application_and_response_counters_survive_the_last_handle() {
    let data = capture("drop");
    let orders = data.metrics.iter().find(|m| m.name == "orders").unwrap();
    let Some(Data::Sum(sum)) = &orders.data else {
        panic!("expected a sum, got {orders:?}");
    };

    let values: Vec<_> = sum.data_points.iter().map(|point| point.value).collect();
    assert_eq!(values, [Some(number_data_point::Value::AsInt(9))]);

    let errors = data.metrics.iter().find(|m| m.name == ERRORS).unwrap();
    assert_eq!(
        response_counts(errors),
        [("kelson.not_found", "not_found", "http", 1)]
    );
}

#[test]
fn shutdown_releases_observable_callbacks() {
    let data = capture("callback");
    assert!(data.metrics.iter().any(|m| m.name == "pending"));
}

#[test]
fn stalled_metric_callback_does_not_block_the_other_signals() {
    let data = capture("stalled");
    assert_eq!(messages(&data), ["before shutdown"]);
    assert_eq!(data.spans.len(), 1);
    assert!(data.stderr.contains("after failure"));
}
