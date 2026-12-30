//! Checks translated JSON-RPC messages, violations and custom bodies.

use kelson_error::{Error, Kind, RenderContext, Renderer, ResponseField, Violation, Violations};
use kelson_i18n::{Catalog, Language, Languages, Value};
use kelson_jsonrpc::JsonRpcError;
use serde_json::json;

use super::text;

fn in_language(tag: &str) -> RenderContext {
    let languages = Languages::new(["en", "ko"]).unwrap();

    RenderContext::new().with_language(languages.for_tag(tag))
}

fn argument(args: &[(&str, Value<'_>)], name: &str) -> Option<i64> {
    args.iter().find_map(|(found, value)| match value {
        Value::Integer(integer) if *found == name => Some(*integer),
        _ => None,
    })
}

#[test]
fn violations_use_their_own_translation_and_keep_fallbacks() {
    struct Messages;

    impl Catalog for Messages {
        fn message(
            &self,
            language: Language,
            key: &str,
            _: Option<&str>,
            args: &[(&str, Value<'_>)],
        ) -> Option<String> {
            assert_eq!(language.as_str(), "en");

            match key {
                "order-limit" => Some(format!("At most {}", argument(args, "max")?)),
                "store-failed" => panic!("internal violations must not look up messages"),
                _ => None,
            }
        }
    }

    let mut violations = Violations::new();
    violations.push_error(
        "/qty",
        Error::new(Kind::InvalidArgument, "order.limit").arg("max", 5),
    );
    violations.push(Violation::new("/email", "validation.email").with_detail("Invalid email"));
    violations.push_error("/store", Error::new(Kind::Internal, "store.failed"));
    let error = Error::from(violations);
    let renderer = Renderer::new().with_catalog(Messages);
    let out = renderer.render(&error, &in_language("en"));
    let data = JsonRpcError::from_rendered(&renderer, &out).data.unwrap();
    assert_eq!(data["errors"], renderer.http_body(&out)["errors"]);
    assert_eq!(data["errors"][0]["detail"], "At most 5");
    assert_eq!(data["errors"][1]["detail"], "Invalid email");
    assert_eq!(
        data["errors"][2],
        json!({"pointer": "/store", "code": "store.failed"})
    );
}

#[test]
fn translations_and_custom_bodies_see_no_internal_details() {
    struct Messages;

    impl Catalog for Messages {
        fn message(
            &self,
            _: Language,
            key: &str,
            attribute: Option<&str>,
            args: &[(&str, Value<'_>)],
        ) -> Option<String> {
            assert!(args.is_empty());
            assert_eq!(attribute, None, "internal errors must not look up help");
            assert!(matches!(key, "kelson-kind-internal" | "kelson-status-500"));

            (key == "kelson-kind-internal").then(|| "Server error".into())
        }
    }

    let mut violations = Violations::new();
    violations.push(Violation::new("/private", "validation.private"));
    let error = Error::new(Kind::Internal, "store.failed")
        .with_public_message("private message")
        .with_help("private help")
        .arg("tenant", "private tenant")
        .with_violations(violations)
        .context("private context");
    let renderer = Renderer::new()
        .with_catalog(Messages)
        .with_body(|error| json!(error));
    let rendered = renderer.render(&error, &in_language("en"));

    let rpc = JsonRpcError::from_rendered(&renderer, &rendered);
    assert_eq!(rpc.message, "Server error");
    let data = rpc.data.unwrap();
    assert_eq!(data["detail"], "Server error");
    assert!(!data.to_string().contains("private"));
    assert_eq!(data, renderer.http_body(&rendered));
}

#[test]
fn texts_fall_back_per_message_and_attribute() {
    let renderer = Renderer::new()
        .with_catalog(text::all())
        .include([ResponseField::Title, ResponseField::Help]);
    let error = Error::new(Kind::NotFound, "order.not_found")
        .arg("order_id", "o-1")
        .with_public_message("order o-1 not found")
        .with_help("check the id");
    let rendered = renderer.render(&error, &in_language("ko"));

    let rpc = JsonRpcError::from_rendered(&renderer, &rendered);
    assert_eq!(rpc.message, rendered.detail);
    assert_eq!(rpc.message, "주문 o-1 없음");
    assert_eq!(rpc.data.unwrap()["help"], "Check o-1");
}
