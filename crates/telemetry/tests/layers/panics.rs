//! What a panic in a layer leaves on standard error and for the caller.

use std::{fs, panic, sync::Arc};

use kelson_telemetry::{
    Config, init_with,
    tracing_subscriber::{Layer, filter::LevelFilter, fmt},
};

#[cfg(feature = "otlp")]
use super::support::json_event;
use super::{
    field_panic::panic_midway_through_a_debug_event,
    probe::{in_probe, json},
    recorder::Recorder,
};

#[test]
fn a_panicking_layer_leaves_the_standard_error_copy() {
    let Some(output) = in_probe(
        "panics::a_panicking_layer_leaves_the_standard_error_copy",
        || {
            let layer = Recorder::create("panics").panicking_on("boom");
            let handle = init_with(json(), [layer.boxed()])?;
            panic::set_hook(Box::new(|_| {}));
            let failed = panic::catch_unwind(|| tracing::info!(target: "shop", "boom"));
            // The default hook reports a failed assertion below.
            drop(panic::take_hook());
            assert!(failed.is_err());
            tracing::info!(target: "shop", "after");

            Ok(handle)
        },
    ) else {
        return;
    };

    assert_eq!(output.messages(), ["boom", "after"]);
    assert_eq!(output.lines("panics"), ["registered", "INFO after []"]);
}

#[cfg(feature = "otlp")]
#[test]
fn a_layer_panic_during_the_plaintext_warning_keeps_the_handle() {
    const WARNING: &str = "OTLP headers are sent unencrypted over plain HTTP";
    let test = "panics::a_layer_panic_during_the_plaintext_warning_keeps_the_handle";
    let Some(output) = in_probe(test, || {
        let layer = Recorder::create("panics").panicking_on(WARNING);
        let collector = kelson_telemetry::OtlpConfig::new("shop", "http://collector.invalid")
            .header("authorization", "secret-marker");
        // A backtrace on standard error can split the JSON warning.
        panic::set_hook(Box::new(|info| {
            let _ = fs::write("panic", info.payload_as_str().unwrap_or_default());
        }));
        let result = init_with(json().otlp(collector), [layer.boxed()]);
        drop(panic::take_hook());
        let handle = result?;
        handle.shutdown().unwrap();

        Ok(handle)
    }) else {
        return;
    };

    assert_eq!(output.read("panic"), "the layer panicked");
    json_event(&output.stderr, WARNING);
}

#[test]
fn a_layer_panic_midway_through_an_event_leaves_json_standard_error_whole() {
    let test = "panics::a_layer_panic_midway_through_an_event_leaves_json_standard_error_whole";
    let Some(output) = in_probe(test, || {
        let file = Arc::new(fs::File::create("json.log").unwrap());
        let layer = fmt::layer()
            .json()
            .with_writer(file)
            .with_filter(LevelFilter::DEBUG);
        let handle = init_with(json(), [layer.boxed()])?;
        panic_midway_through_a_debug_event();

        Ok(handle)
    }) else {
        return;
    };

    assert_eq!(output.messages(), ["careful"]);
    assert!(!output.stderr.contains("4111"), "{}", output.stderr);
}

#[test]
fn a_layer_panic_midway_through_an_event_leaves_pretty_standard_error_whole() {
    let test = "panics::a_layer_panic_midway_through_an_event_leaves_pretty_standard_error_whole";
    let Some(output) = in_probe(test, || {
        let file = Arc::new(fs::File::create("pretty.log").unwrap());
        let layer = fmt::layer()
            .pretty()
            .with_ansi(true)
            .with_writer(file)
            .with_filter(LevelFilter::DEBUG);
        let handle = init_with(Config::default(), [layer.boxed()])?;
        panic_midway_through_a_debug_event();

        Ok(handle)
    }) else {
        return;
    };

    assert!(output.stderr.contains("careful"), "{}", output.stderr);
    for leaked in ["debug only", "4111", "\x1b"] {
        assert!(!output.stderr.contains(leaked), "{}", output.stderr);
    }
}
