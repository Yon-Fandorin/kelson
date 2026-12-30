use opentelemetry_proto::tonic::{
    common::v1::{AnyValue, any_value::Value},
    metrics::v1::{AggregationTemporality, Metric, metric::Data, number_data_point},
};

use super::{
    collector::{Capture, ERRORS},
    support::json_event,
};

// The warning that `init` logs for headers that reach another host unencrypted.
pub const UNENCRYPTED: &str = "OTLP headers are sent unencrypted";

pub fn assert_signals(data: &Capture, sampled: bool) {
    // The SDK groups records by scope before encoding.
    let mut records = messages(data);
    records.sort_unstable();
    assert_eq!(
        records,
        ["debug enabled", "nested", "nested span", "outer", "paid"]
    );

    assert_eq!(data.metrics.len(), 2);
    let errors = data.metrics.iter().find(|m| m.name == ERRORS).unwrap();
    assert_eq!(
        response_counts(errors),
        [("kelson.internal", "internal", "http", 1)]
    );

    let metric = data.metrics.iter().find(|m| m.name == "orders").unwrap();
    let Some(Data::Sum(sum)) = &metric.data else {
        panic!("expected a sum");
    };

    assert_eq!(sum.data_points.len(), 1);
    assert_eq!(
        sum.data_points[0].value,
        Some(number_data_point::Value::AsInt(7))
    );

    for message in ["paid", "debug enabled", "local only", "after shutdown"] {
        assert!(
            data.stderr.contains(message),
            "missing {message}, sampled={sampled}"
        );
    }

    // The filter was off when "order" and "charge" were created, so standard error omits them.
    let paid = json_event(&data.stderr, "paid");
    assert!(paid.get("span").is_none(), "{paid}");
    assert!(paid.get("spans").is_none(), "{paid}");
    assert!(data.stderr.contains("formatted"));
    assert!(data.stderr.contains("SDK warning"));
    assert!(!data.stderr.contains("kelson.internal"));
    assert!(!data.stderr.contains("hidden"));
    assert!(!data.stderr.contains("secret-marker"));
}

pub fn response_counts(metric: &Metric) -> Vec<(&str, &str, &str, i64)> {
    assert_eq!(metric.name, ERRORS);
    assert_eq!(metric.unit, "{error}");
    assert_eq!(
        metric.description,
        "Response errors that this process reported."
    );

    counter_counts(metric, ["code", "kind", "transport"])
        .into_iter()
        .map(|([code, kind, transport], count)| (code, kind, transport, count))
        .collect()
}

fn counter_counts<'a, const N: usize>(
    metric: &'a Metric,
    keys: [&str; N],
) -> Vec<([&'a str; N], i64)> {
    let Some(Data::Sum(sum)) = &metric.data else {
        panic!("expected a sum");
    };

    assert!(sum.is_monotonic);
    assert_eq!(
        sum.aggregation_temporality(),
        AggregationTemporality::Cumulative
    );
    let mut counts = Vec::new();
    for point in &sum.data_points {
        assert_eq!(point.attributes.len(), N);
        let attribute = |key: &str| {
            let item = point.attributes.iter().find(|a| a.key == key).unwrap();
            let Some(Value::StringValue(text)) = &item.value.as_ref().unwrap().value else {
                panic!("expected a string for {key}");
            };

            text.as_str()
        };

        let Some(number_data_point::Value::AsInt(count)) = point.value else {
            panic!("expected an integer count");
        };

        counts.push((keys.map(attribute), count));
    }

    counts.sort_unstable();

    counts
}

pub fn messages(data: &Capture) -> Vec<&str> {
    data.logs
        .iter()
        .map(|log| {
            let Some(AnyValue {
                value: Some(Value::StringValue(body)),
            }) = &log.body
            else {
                panic!("missing log message");
            };

            body.as_str()
        })
        .collect()
}
