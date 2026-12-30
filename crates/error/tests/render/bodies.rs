//! Checks the fields and retry hints in HTTP responses.

use std::{
    panic::{RefUnwindSafe, UnwindSafe},
    time::Duration,
};

use kelson_error::{Error, Kind, RenderContext, Renderer, ResponseField, Violations};
use serde_json::json;

use super::fixtures::not_found;

#[test]
fn a_context_can_cross_threads_and_catch_unwind() {
    // It compiles only while the type has these.
    fn has_them<T: Send + Sync + Unpin + UnwindSafe + RefUnwindSafe>() {}

    has_them::<RenderContext>();
}

#[test]
fn default_bodies_omit_optional_fields() {
    let context = RenderContext::new().with_trace_id("4bf92f3577b34da6");
    let renderer = Renderer::new();
    let rendered = renderer.render(&not_found(), &context);

    assert_eq!(
        renderer.http_body(&rendered),
        json!({ "detail": "order o-1 not found", "code": "order.not_found" })
    );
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
    let body = renderer.http_body(&renderer.render(&error, &context));
    assert!(body.get("args").is_none());
    assert_eq!(
        body["errors"],
        json!([
            {"pointer": "/qty", "code": "order.too_many", "args": {"max": 5}},
            {"pointer": "/store", "code": "kelson.internal"}
        ])
    );
}

#[test]
fn optional_fields_include_the_overridden_http_status() {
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
    assert_eq!(error.render(&renderer, &context), rendered);
    let expected = json!({
        "type": "https://example.com/errors#order.not_found",
        "title": "Gone",
        "status": 410,
        "detail": "order o-1 not found",
        "code": "order.not_found",
        "kind": "not_found",
        "help": "check the id",
        "args": { "order_id": "o-1" },
        "trace_id": "4bf92f3577b34da6",
    });
    assert_eq!(renderer.http_body(&rendered), expected);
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
        renderer.http_body(&rendered),
        json!({
            "type": "about:blank",
            "title": "Not Found",
            "status": 404,
            "detail": Kind::NotFound.default_message(),
            "code": "kelson.not_found",
            "kind": "not_found",
        })
    );
}

#[test]
fn custom_body_keeps_the_http_retry_hint() {
    let renderer = Renderer::new()
        .with_body(|error| json!({ "error": { "code": error.code, "message": error.detail } }));
    let error = not_found().with_retry_after(Duration::from_secs(3));
    let rendered = renderer.render(&error, &RenderContext::new());

    let expected =
        json!({ "error": { "code": "order.not_found", "message": "order o-1 not found" } });
    assert_eq!(renderer.http_body(&rendered), expected);
    assert_eq!(renderer.content_type(), "application/json");
    assert_eq!(rendered.retry_after_seconds(), Some(3));
}

#[test]
fn retry_hints_round_up_to_seconds() {
    let renderer = Renderer::new();
    for (delay, seconds) in [
        (Duration::ZERO, 0),
        (Duration::from_nanos(1), 1),
        (Duration::from_micros(1001), 1),
        (Duration::from_millis(1500), 2),
        (Duration::MAX, u64::MAX),
    ] {
        let error = not_found().with_retry_after(delay);
        let rendered = renderer.render(&error, &RenderContext::new());
        assert_eq!(rendered.retry_after_seconds(), Some(seconds), "{delay:?}");
    }
}
