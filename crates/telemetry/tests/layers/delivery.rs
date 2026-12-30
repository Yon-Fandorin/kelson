//! Which callbacks, spans and events reach a layer, and which it turns away.

use kelson_telemetry::{
    init_with,
    tracing_subscriber::{Layer, filter::LevelFilter},
};
use tracing::{Level, Span, callsite::Callsite, field, metadata::Kind};

use super::{
    probe::{in_probe, json},
    recorder::Recorder,
    support::json_event,
};

#[test]
fn a_layer_receives_every_callback_of_the_spans_and_events() {
    let Some(output) = in_probe(
        "delivery::a_layer_receives_every_callback_of_the_spans_and_events",
        || {
            let handle = init_with(json(), [Recorder::create("all").boxed()])?;
            let order = tracing::info_span!(target: "shop", "order", color = field::Empty);
            let audit = tracing::info_span!(target: "shop", "audit");
            order.record("color", "red");
            order.follows_from(&audit);
            order.in_scope(|| {
                tracing::info!(target: "shop", "placed");
                // A layer without a level hint may want every level.
                tracing::trace!(target: "shop", "priced");
            });
            drop(order);
            drop(audit);

            Ok(handle)
        },
    ) else {
        return;
    };

    // The internal root span of the subscriber stays out.
    assert_eq!(
        output.lines("all"),
        [
            "registered",
            "callsite order",
            "new order",
            "callsite audit",
            "new audit",
            "record order",
            "follows order audit",
            "enter order",
            r#"INFO placed ["order"]"#,
            r#"TRACE priced ["order"]"#,
            "exit order",
            "close order",
            "close audit",
        ]
    );
}

#[test]
fn a_layer_filter_is_apart_from_the_standard_error_level() {
    let Some(output) = in_probe(
        "delivery::a_layer_filter_is_apart_from_the_standard_error_level",
        || {
            let layer = Recorder::create("debug").with_filter(LevelFilter::DEBUG);
            let handle = init_with(json(), [layer.boxed()])?;
            {
                let _query = tracing::debug_span!(target: "shop", "query").entered();
                tracing::info!(target: "shop", "inside");
                tracing::debug!(target: "shop", "detail");
                tracing::trace!(target: "shop", "noise");
            }

            tracing::info!(target: "shop", "ready");

            // The level of the settings does not reach the layer.
            handle.set_level("off")?;
            tracing::info!(target: "shop", "quiet");
            handle.set_level("trace")?;
            tracing::trace!(target: "shop", "loud");

            Ok(handle)
        },
    ) else {
        return;
    };

    assert_eq!(
        output.lines("debug"),
        [
            "registered",
            "callsite query",
            "new query",
            "enter query",
            r#"INFO inside ["query"]"#,
            r#"DEBUG detail ["query"]"#,
            "exit query",
            "close query",
            "INFO ready []",
            "INFO quiet []",
        ]
    );
    assert_eq!(output.messages(), ["inside", "ready", "loud"]);
    // Standard error does not list a span that its level rejects.
    let inside = json_event(&output.stderr, "inside");
    assert!(inside.get("span").is_none(), "{inside}");
}

#[test]
fn each_layer_rejects_only_for_itself() {
    let Some(output) = in_probe("delivery::each_layer_rejects_only_for_itself", || {
        let warnings = Recorder::create("warnings").and_then(LevelFilter::WARN);
        let picky = Recorder::create("picky")
            .skipping("secret")
            .dropping("noisy");
        let handle = init_with(json(), vec![warnings.boxed(), picky.boxed()])?;
        tracing::info!(target: "shop", "ready");
        tracing::warn!(target: "shop", "careful");
        tracing::info!(target: "secret", "token");
        tracing::info!(target: "shop", "noisy");
        {
            let _vault = tracing::info_span!(target: "secret", "vault").entered();
            tracing::info!(target: "shop", "inside vault");
        }

        Ok(handle)
    }) else {
        return;
    };

    assert_eq!(output.lines("warnings"), ["registered", "WARN careful []"]);
    assert_eq!(
        output.lines("picky"),
        [
            "registered",
            "INFO ready []",
            "WARN careful []",
            "callsite vault",
            "INFO inside vault []",
        ]
    );
    assert_eq!(
        output.messages(),
        ["ready", "careful", "token", "noisy", "inside vault"]
    );
    assert_eq!(
        json_event(&output.stderr, "inside vault")["span"]["name"],
        "vault"
    );
}

#[test]
fn events_a_layer_emits_while_handling_are_dropped() {
    let Some(output) = in_probe(
        "delivery::events_a_layer_emits_while_handling_are_dropped",
        || {
            let handle = init_with(json(), [Recorder::create("echo").echoing().boxed()])?;
            let order = tracing::info_span!(target: "shop", "order", color = field::Empty);
            order.record("color", "red");
            order.in_scope(|| tracing::info!(target: "shop", "placed"));

            Ok(handle)
        },
    ) else {
        return;
    };

    assert_eq!(output.messages(), ["placed"]);
    // The layer tried to emit from each of the three callbacks and received none of those events.
    assert_eq!(
        output.lines("echo"),
        [
            "registered",
            "callsite order",
            "new order",
            "echo",
            "record order",
            "echo",
            "enter order",
            r#"INFO placed ["order"]"#,
            "echo",
            "exit order",
            "close order",
        ]
    );
}

#[test]
fn levels_that_no_output_wants_stay_disabled() {
    let Some(output) = in_probe(
        "delivery::levels_that_no_output_wants_stay_disabled",
        || {
            let layer = Recorder::create("debug").with_filter(LevelFilter::DEBUG);
            let handle = init_with(json().level("off"), [layer.boxed()])?;
            assert!(tracing::enabled!(target: "shop", Level::DEBUG));
            assert!(!tracing::enabled!(target: "shop", Level::TRACE));
            assert!(tracing::trace_span!(target: "shop", "unwanted").is_disabled());

            // Direct constructors at such a level share one empty span.
            let site = tracing::callsite!(
                name: "direct",
                kind: Kind::SPAN,
                target: "shop",
                level: Level::TRACE,
                fields:
            );
            let values = site.metadata().fields().value_set(&[]);
            let first = Span::new_root(site.metadata(), &values);
            let second = Span::new_root(site.metadata(), &values);
            assert_eq!(first.id(), second.id());

            // Standard error can want what the layer does not.
            handle.set_level("trace")?;
            assert!(tracing::enabled!(target: "shop", Level::TRACE));
            tracing::trace!(target: "shop", "loud");
            // No output lists the shared span.
            tracing::info!(target: "shop", parent: &first, "below");

            Ok(handle)
        },
    ) else {
        return;
    };

    assert_eq!(output.messages(), ["loud", "below"]);
    let below = json_event(&output.stderr, "below");
    assert!(below.get("span").is_none(), "{below}");
    // Only the event at a level of the layer reached it.
    assert_eq!(output.lines("debug"), ["registered", "INFO below []"]);
}
