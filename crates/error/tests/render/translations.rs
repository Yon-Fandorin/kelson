//! Checks language selection, catalog translations and the fields visible to custom bodies.

use kelson_error::{Error, Kind, RenderContext, Renderer, Violation, Violations};
use kelson_i18n::{Catalog, Language, Languages, Value};
use serde_json::json;

use super::fixtures::not_found;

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
fn without_a_catalog_only_common_messages_have_a_language() {
    let renderer = Renderer::new();
    let language = |error: Error| renderer.render(&error, &RenderContext::new()).language;

    // The application wrote this message, so its language is unknown.
    assert_eq!(language(not_found()), None);
    for error in [Error::from_kind(Kind::NotFound), Error::msg("private")] {
        assert_eq!(language(error).map(Language::as_str), Some("en"));
    }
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
    let http = renderer.http_body(&out);
    assert_eq!(http["errors"][0]["detail"], "At most 5");
    assert_eq!(http["errors"][1]["detail"], "Invalid email");
    assert_eq!(
        http["errors"][2],
        json!({"pointer": "/store", "code": "store.failed"})
    );

    let original = renderer.render(&error, &RenderContext::new());
    assert!(
        renderer.http_body(&original)["errors"][0]
            .get("detail")
            .is_none()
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
    assert_eq!(error.to_record().contexts, ["private context"]);
    assert!(format!("{error:#}").contains("private context"));

    let fallback = Renderer::new().render(&error, &RenderContext::new());
    assert_eq!(fallback.detail, Kind::Internal.default_message());
    assert!(!json!(fallback).to_string().contains("private"));

    let korean = Renderer::new().render(&error, &in_language("ko"));
    assert_eq!(korean.detail, "내부 오류가 발생했습니다.");
    assert!(korean.help.is_none());
    assert!(korean.args.is_empty());

    let renderer = Renderer::new()
        .with_catalog(Messages)
        .with_body(|error| json!(error));
    let rendered = renderer.render(&error, &in_language("en"));

    let body = renderer.http_body(&rendered);
    assert_eq!(body["detail"], "Server error");
    assert!(!body.to_string().contains("private"));
    // The language is HTTP metadata only.
    assert!(body.get("language").is_none());
}
