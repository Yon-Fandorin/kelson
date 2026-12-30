//! Direct event and span creation bypasses the enabled check that the `tracing` macros perform.

use kelson_telemetry::{Error, Handle};
use tracing::{Event, Level, Span, callsite::Callsite, field, metadata::Kind};
use tracing_log::{LogTracer, log};

pub const USER_SPAN_MESSAGE: &str = "inside user span";

pub fn exercise_direct_events(handle: &Handle) -> Result<(), Error> {
    LogTracer::init().unwrap();
    let site = tracing::callsite!(
        name: "direct",
        kind: Kind::EVENT,
        target: "shop",
        level: Level::INFO,
        fields: message
    );
    let fields = site.metadata().fields();
    let message = fields.field("message").unwrap();

    for level in ["off", "shop=info", "off"] {
        handle.set_level(level)?;
        let text = if level == "off" {
            "filtered"
        } else {
            "direct event"
        };

        Event::dispatch(
            site.metadata(),
            &fields.value_set(&[(&message, Some(&text as &dyn field::Value))]),
        );
        log::info!(target: "shop", "log bridge");
    }

    Ok(())
}

pub fn exercise_direct_spans(handle: &Handle) -> Result<(), Error> {
    let site = tracing::callsite!(
        name: "direct_root",
        kind: Kind::SPAN,
        target: "shop",
        level: Level::DEBUG,
        fields: marker
    );
    let fields = site.metadata().fields();
    let marker = fields.field("marker").unwrap();

    for (level, value, message) in [
        ("shop=info", "hidden-marker", "inside rejected"),
        ("shop=debug", "visible-marker", "inside allowed"),
    ] {
        handle.set_level(level)?;
        let span = Span::new_root(
            site.metadata(),
            &fields.value_set(&[(&marker, Some(&value as &dyn field::Value))]),
        );
        let _entered = span.enter();
        tracing::info!(target: "shop", "{message}");
    }

    handle.set_level("shop=info")?;
    {
        let outer = tracing::info_span!(target: "shop", "visible_outer");
        assert!(outer.id().is_some());
        let _entered = outer.enter();
        {
            let value = "hidden-parent-marker";
            let rejected = Span::new_root(
                site.metadata(),
                &fields.value_set(&[(&marker, Some(&value as &dyn field::Value))]),
            );
            assert!(rejected.id().is_some());
            tracing::info!(target: "shop", parent: &rejected, "rejected parent");

            let child = tracing::info_span!(target: "shop", parent: &rejected, "visible_child");
            let _entered = child.enter();
            tracing::info!(target: "shop", "inside child");
        }

        exercise_direct_children(handle, &outer)?;
    }

    handle.set_level("shop=info,kelson::telemetry::export=trace")?;
    {
        let span = tracing::trace_span!(target: "kelson::telemetry::export", "suppressed");
        let _entered = span.enter();
        tracing::info!(target: "shop", "{USER_SPAN_MESSAGE}");
    }

    handle.set_level("shop=info")?;
    assert!(!tracing::enabled!(target: "kelson::telemetry::export", Level::TRACE));

    handle.set_level("info")
}

fn exercise_direct_children(handle: &Handle, outer: &Span) -> Result<(), Error> {
    let site = tracing::callsite!(
        name: "direct_nested",
        kind: Kind::SPAN,
        target: "shop",
        level: Level::DEBUG,
        fields: marker
    );
    let metadata = site.metadata();
    let fields = metadata.fields();
    let marker = fields.field("marker").unwrap();

    for (level, contextual_marker, explicit_marker, contextual, explicit) in [
        (
            "shop=info",
            "hidden-contextual-marker",
            "hidden-explicit-marker",
            "contextual rejected",
            "explicit rejected",
        ),
        (
            "shop=debug",
            "visible-contextual-marker",
            "visible-explicit-marker",
            "contextual allowed",
            "explicit allowed",
        ),
    ] {
        handle.set_level(level)?;
        {
            let span = Span::new(
                metadata,
                &fields.value_set(&[(&marker, Some(&contextual_marker as &dyn field::Value))]),
            );
            let _entered = span.enter();
            tracing::info!(target: "shop", "{contextual}");
        }

        {
            let span = Span::child_of(
                outer,
                metadata,
                &fields.value_set(&[(&marker, Some(&explicit_marker as &dyn field::Value))]),
            );
            let _entered = span.enter();
            tracing::info!(target: "shop", "{explicit}");
        }
    }

    Ok(())
}
