//! Span fields that standard error and a layer both format.

use std::{error::Error as StdError, fs, sync::Arc};

use kelson_telemetry::{
    Config, init_with,
    tracing_subscriber::{Layer, fmt},
};
use tracing::field;

use super::{
    probe::{in_probe, json},
    support::json_event,
};

#[test]
fn a_layer_leaves_the_standard_error_fields_unchanged() {
    let Some(output) = in_probe(
        "fields::a_layer_leaves_the_standard_error_fields_unchanged",
        || {
            // The same field formatter as standard error, with the default terminal colors.
            let file = Arc::new(fs::File::create("pretty.log").unwrap());
            let layer = fmt::layer().pretty().with_writer(file);
            let handle = init_with(Config::default(), [layer.boxed()])?;
            let order =
                tracing::info_span!(target: "shop", "order", size = 2, color = field::Empty);
            order.record("color", "red");
            order.in_scope(|| tracing::info!(target: "shop", "placed"));

            Ok(handle)
        },
    ) else {
        return;
    };

    assert!(
        output.stderr.contains(r#"with size: 2, color: "red""#),
        "{}",
        output.stderr
    );
    assert_eq!(
        output.stderr.matches("color").count(),
        1,
        "{}",
        output.stderr
    );
    assert!(!output.stderr.contains('\x1b'), "{}", output.stderr);
    let layer = output.read("pretty.log");
    assert_eq!(layer.matches("color").count(), 1, "{layer}");
}

#[test]
fn standard_error_and_a_json_layer_keep_sources_recorded_after_span_creation() {
    let test = "fields::standard_error_and_a_json_layer_keep_sources_recorded_after_span_creation";
    let Some(output) = in_probe(test, || {
        let file = Arc::new(fs::File::create("json.log").unwrap());
        let layer = fmt::layer().json().with_writer(file);
        let handle = init_with(json(), [layer.boxed()])?;
        let order = tracing::info_span!(target: "shop", "order", size = 2, error = field::Empty);
        let error = kelson_error::Error::msg("out of stock")
            .context("order failed")
            .into_boxed_dyn_error();
        let error: &dyn StdError = &*error;
        order.record("error", error);
        order.in_scope(|| tracing::info!(target: "shop", error, "rejected"));

        Ok(handle)
    }) else {
        return;
    };

    for text in [&output.stderr, &output.read("json.log")] {
        let event = json_event(text, "rejected");
        assert_eq!(event["span"]["size"], 2, "{text}");
        for fields in [&event["span"], &event["fields"]] {
            assert_eq!(fields["error"], "order failed", "{text}");
            assert_eq!(
                fields["error.sources"],
                serde_json::json!(["out of stock"]),
                "{text}"
            );
        }
    }
}
