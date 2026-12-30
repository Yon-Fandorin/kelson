//! Checks the fields and retry hints in JSON-RPC responses.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use kelson_error::{Error, Kind, RenderContext, Renderer, ResponseField, Violations};
use kelson_jsonrpc::JsonRpcError;
use serde_json::{Value, json};

#[test]
fn default_bodies_omit_optional_fields() {
    let context = RenderContext::new().with_trace_id("4bf92f3577b34da6");
    let renderer = Renderer::new();
    let rendered = renderer.render(&not_found(), &context);

    let rpc = JsonRpcError::from_rendered(&renderer, &rendered);
    assert_eq!(rpc.code, 5);
    assert_eq!(rpc.message, rendered.detail);
    assert_eq!(rpc.data, Some(json!({"code": "order.not_found"})));
}

#[test]
fn default_bodies_include_only_public_violation_arguments() {
    let mut violations = Violations::new();
    violations.check(false, "/qty", || {
        Error::new(Kind::InvalidArgument, "order.too_many").arg("max", 5)
    });

    violations.push_error("/store", Error::msg("private").arg("tenant", "private"));
    let error = violations
        .finish()
        .unwrap_err()
        .with_retry_after(Duration::from_secs(1));

    let renderer = Renderer::new();
    let context = RenderContext::new();
    let data = JsonRpcError::render(&renderer, &error, &context)
        .data
        .unwrap();
    assert_eq!(data["retry_after_ms"], 1000);
    assert!(data.get("args").is_none());
    assert_eq!(
        data["errors"],
        json!([
            {"pointer": "/qty", "code": "order.too_many", "args": {"max": 5}},
            {"pointer": "/store", "code": "kelson.internal"}
        ])
    );
}

#[test]
fn optional_fields_exclude_http_metadata() {
    let context = RenderContext::new().with_trace_id("4bf92f3577b34da6");
    let renderer = Renderer::new()
        .with_docs_url("https://example.com/errors#{code}")
        .include([
            ResponseField::Status,
            ResponseField::Title,
            ResponseField::Kind,
            ResponseField::Help,
            ResponseField::Args,
            ResponseField::TraceId,
        ]);
    let error = not_found().with_status(410);
    let rendered = renderer.render(&error, &context);
    let expected = json!({
        "code": "order.not_found",
        "kind": "not_found",
        "help": "check the id",
        "args": { "order_id": "o-1" },
        "trace_id": "4bf92f3577b34da6",
    });
    assert_eq!(
        JsonRpcError::from_rendered(&renderer, &rendered)
            .data
            .unwrap(),
        expected
    );
}

#[test]
fn enabled_members_without_a_value_are_left_out() {
    let renderer = Renderer::new().include([
        ResponseField::Status,
        ResponseField::Type,
        ResponseField::Title,
        ResponseField::Kind,
        ResponseField::Help,
        ResponseField::Args,
        ResponseField::TraceId,
    ]);
    let error = Error::from_kind(Kind::NotFound);
    let rendered = renderer.render(&error, &RenderContext::new());

    assert_eq!(
        JsonRpcError::from_rendered(&renderer, &rendered).data,
        Some(json!({"code": "kelson.not_found", "kind": "not_found"}))
    );
}

#[test]
fn custom_body_replaces_all_error_data() {
    let renderer = Renderer::new()
        .with_body(|error| json!({ "error": { "code": error.code, "message": error.detail } }));
    let error = not_found().with_retry_after(Duration::from_secs(3));
    let rendered = renderer.render(&error, &RenderContext::new());

    let expected =
        json!({ "error": { "code": "order.not_found", "message": "order o-1 not found" } });

    let encoded = JsonRpcError::from_rendered(&renderer, &rendered);
    assert_eq!(encoded.code, 5);
    assert_eq!(encoded.data, Some(expected));
}

#[test]
fn a_custom_null_body_runs_once_and_stays_null() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&calls);
    let renderer = Renderer::new().with_body(move |_| {
        count.fetch_add(1, Ordering::Relaxed);
        Value::Null
    });

    let rpc = JsonRpcError::render(&renderer, &not_found(), &RenderContext::new());
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(rpc.data, Some(Value::Null));
}

#[test]
fn retry_hints_round_up_to_milliseconds() {
    let renderer = Renderer::new();
    for (delay, millis) in [
        (Duration::ZERO, 0),
        (Duration::from_nanos(1), 1),
        (Duration::from_micros(1001), 2),
        (Duration::from_millis(1500), 1500),
        (Duration::MAX, u64::MAX),
    ] {
        let error = not_found().with_retry_after(delay);
        let rendered = renderer.render(&error, &RenderContext::new());
        assert_eq!(
            JsonRpcError::from_rendered(&renderer, &rendered)
                .data
                .unwrap()["retry_after_ms"],
            millis,
            "{delay:?}"
        );
    }
}

fn not_found() -> Error {
    Error::new(Kind::NotFound, "order.not_found")
        .arg("order_id", "o-1")
        .with_public_message("order o-1 not found")
        .with_help("check the id")
}
