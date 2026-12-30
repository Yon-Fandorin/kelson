//! Which translation a render takes, and how its arguments are shown.

#![cfg(test)]

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use kelson_error::{
    __private::{with_catalog, with_request_language},
    Code, Error, Kind, RenderContext, Rendered, Renderer, ResponseField, Violation, Violations,
    builtin,
};
use kelson_i18n::{__private::request_language, Catalog, Language, Languages, Value};

mod fallback_text {
    kelson_i18n::texts!("tests/fallback_locales", ["en", "ko"]);
}

mod text {
    kelson_i18n::texts!("tests/locales", ["en", "ko"]);
}

#[cfg(feature = "testkit")]
mod catalog {
    use kelson_error::{CodeInfo, Kind};

    use super::text;

    const fn code(code: &'static str, arguments: &'static [&'static str]) -> CodeInfo {
        CodeInfo::new(code, Kind::InvalidArgument, "test").with_arg_names(arguments)
    }

    kelson_error::assert_catalog!(
        text::all(),
        [
            code("order.not_found", &["id"]),
            code("order.not-found", &[]),
            code("404", &[]),
            code("order.qty_too_large", &["max"]),
            code("order.share", &[]),
            code("order.count", &["count"]),
            code("order.id", &["id", "port"]),
            code("order.price", &["price"]),
            code(
                "order.blocked",
                &[
                    "retryable",
                    "items",
                    "limits",
                    "names",
                    "big",
                    "ratio",
                    "owner"
                ]
            ),
            code("order.item", &["strict", "allowed"]),
            code("order.gap", &["note"]),
            code("order.text", &[]),
        ]
    );
}

fn renderer() -> Renderer {
    Renderer::new()
        .with_catalog(text::all())
        .include([ResponseField::Help])
}

// Renders for the language that an application with `supported` chooses for `tag`.
fn render_for(supported: &[&str], tag: &str, error: &Error) -> Rendered {
    let language = Languages::new(supported).unwrap().for_tag(tag);

    renderer().render(error, &RenderContext::new().with_language(language))
}

fn in_language(tag: &str) -> RenderContext {
    let languages = Languages::new(["en", "ko"]).unwrap();

    RenderContext::new().with_language(languages.for_tag(tag))
}

fn render(tag: &str, error: &Error) -> Rendered {
    renderer().render(error, &in_language(tag))
}

fn language(rendered: &Rendered) -> Option<&str> {
    rendered.language.map(Language::as_str)
}

fn error(code: impl Into<Code<'static>>) -> Error {
    Error::new(Kind::InvalidArgument, code)
}

// Returns the detail and help of `code` for `tag`.
fn worded(tag: &str, code: impl Into<Code<'static>>) -> (String, Option<String>) {
    let rendered = render(tag, &error(code));

    (rendered.detail, rendered.help)
}

fn pair(detail: &str, help: &str) -> (String, Option<String>) {
    (detail.to_owned(), Some(help.to_owned()))
}

#[test]
fn the_catalog_of_a_context_comes_after_that_of_the_renderer() {
    // Translates the listed keys as `prefix` and the key.
    struct Keys(&'static str, &'static [&'static str]);

    impl Catalog for Keys {
        fn message(
            &self,
            _: Language,
            key: &str,
            attribute: Option<&str>,
            _: &[(&str, Value<'_>)],
        ) -> Option<String> {
            (attribute.is_none() && self.1.contains(&key)).then(|| format!("{} {key}", self.0))
        }
    }

    let renderer = Renderer::new().with_catalog(Keys("renderer", &["order-closed"]));
    let catalog = Keys("context", &["order-closed", "order-sold"]);
    let context = with_catalog(in_language("ko"), catalog);
    let detail = |code| {
        renderer
            .render(&Error::new(Kind::NotFound, code), &context)
            .detail
    };

    assert_eq!(detail("order.closed"), "renderer order-closed");
    assert_eq!(detail("order.sold"), "context order-sold");
}

#[test]
fn a_request_language_is_read_at_each_render() {
    let languages = Languages::new(["en", "ko"]).unwrap();
    let requested = request_language(languages, languages.default_language());
    let context = with_request_language(RenderContext::new(), requested.clone());
    let rendered_language = || {
        let rendered = Renderer::new().render(&Error::from_kind(Kind::NotFound), &context);

        rendered.language.unwrap().to_string()
    };

    assert_eq!(rendered_language(), "en");
    assert!(requested.set("ko"));
    assert_eq!(rendered_language(), "ko");

    // A language set later takes the place of the request language.
    let fixed = context.clone().with_language(languages.for_tag("en"));
    let rendered = Renderer::new().render(&Error::from_kind(Kind::NotFound), &fixed);
    assert_eq!(rendered.language.unwrap().as_str(), "en");
}

#[test]
fn a_render_asks_the_catalog_for_each_language_in_turn() {
    struct Recorded(Arc<Mutex<Vec<String>>>);

    impl Catalog for Recorded {
        fn message(
            &self,
            language: Language,
            key: &str,
            attribute: Option<&str>,
            _: &[(&str, Value<'_>)],
        ) -> Option<String> {
            let attribute = attribute.map_or_else(String::new, |name| format!(".{name}"));
            self.0
                .lock()
                .unwrap()
                .push(format!("{language} {key}{attribute}"));

            (language.as_str() == "en" && key == "order-too_many" && attribute.is_empty())
                .then(|| "Too many".to_owned())
        }
    }

    let calls = Arc::new(Mutex::new(Vec::new()));
    let renderer = Renderer::new().with_catalog(Recorded(Arc::clone(&calls)));
    let error = Error::new(Kind::InvalidArgument, "order.too_many").with_help("Order fewer");

    let rendered = renderer.render(&error, &in_language("ko"));

    assert_eq!(rendered.detail, "Too many");
    assert_eq!(rendered.language.map(Language::as_str), Some("en"));
    assert_eq!(rendered.help.as_deref(), Some("Order fewer"));
    assert_eq!(rendered.title, "잘못된 요청");
    assert_eq!(
        *calls.lock().unwrap(),
        [
            "ko order-too_many",
            "en order-too_many",
            "ko order-too_many.help",
            "en order-too_many.help",
            "ko kelson-status-400",
        ]
    );

    calls.lock().unwrap().clear();
    let untranslated = renderer.render(&error, &RenderContext::new());
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(untranslated.title, "Bad Request");
}

#[test]
fn texts_fall_back_per_message_and_attribute() {
    let renderer = Renderer::new()
        .with_catalog(fallback_text::all())
        .include([ResponseField::Title, ResponseField::Help]);
    let context = in_language("ko");

    let found = Error::new(Kind::NotFound, "order.not_found")
        .arg("order_id", "o-1")
        .with_public_message("order o-1 not found")
        .with_help("check the id");
    let out = renderer.render(&found, &context);
    assert_eq!(out.title, "없음");
    assert_eq!(out.detail, "주문 o-1 없음");
    // Korean has no help, so the default language's stands in.
    assert_eq!(out.help.as_deref(), Some("Check o-1"));
    assert_eq!(renderer.http_body(&out)["help"], "Check o-1");

    // The Korean message shows an argument that this error lacks, so English stands in.
    let lacking = Error::new(Kind::NotFound, "order.other").arg("order_id", "o-2");
    assert_eq!(renderer.render(&lacking, &context).detail, "Other o-2");

    let unknown = Error::new(Kind::NotFound, "other.missing")
        .with_public_message("original")
        .with_help("original help");
    let fallback = renderer.render(&unknown, &context);
    assert_eq!(fallback.detail, "original");
    assert_eq!(fallback.help.as_deref(), Some("original help"));
    assert_eq!(
        renderer.render(&found, &RenderContext::new()).detail,
        "order o-1 not found"
    );
}

#[test]
fn a_text_of_the_program_is_no_translation_of_an_error() {
    let renderer = Renderer::new().with_catalog(fallback_text::all());
    let context = in_language("ko");
    let korean = context.language().unwrap();
    assert_eq!(
        korean.text(fallback_text::Text::OrderClosed),
        "문구로 보이는 것"
    );

    let error = Error::new(Kind::NotFound, "order.closed").with_public_message("Closed");

    assert_eq!(renderer.render(&error, &context).detail, "Closed");
}

#[test]
fn translates_codes_with_different_separators() {
    for (code, expected) in [("order.not-found", "Hyphenated"), ("404", "Number")] {
        assert_eq!(render("en", &error(code)).detail, expected, "{code}");
    }

    let found = error("order.not_found").arg("id", "o-1");
    assert_eq!(render("en", &found).detail, "Order o-1 not found");
}

#[test]
fn the_application_comes_before_kelson_in_each_language() {
    // The application words it anew in English only, so Korean keeps kelson's Korean.
    assert_eq!(
        worded("ko", builtin::DRAINING),
        pair("서버를 종료하고 있습니다.", "잠시 후 다시 시도해 주세요.")
    );
    let rendered = render("en", &error(builtin::DRAINING));
    assert_eq!(rendered.detail, "The server is going away.");
    assert_eq!(language(&rendered), Some("en"));
}

#[test]
fn parents_come_before_the_default_of_the_list() {
    let supported = ["en", "ko-KR", "ja"];

    // The built-in timeout message uses the translation of the deadline_exceeded kind.
    let rendered = render_for(&supported, "ko-KR", &error(builtin::TIMEOUT));
    assert_eq!(rendered.detail, "너무 늦었습니다.");
    assert_eq!(language(&rendered), Some("ko"));
    // Without a translation, the default of the list stands in.
    let rendered = render_for(&["en", "ja"], "ja", &error(builtin::TIMEOUT));
    assert_eq!(rendered.detail, "The operation timed out.");
    assert_eq!(language(&rendered), Some("en"));
    let rendered = render_for(&["ko", "ja"], "ja", &error("order.not-found"));
    assert_eq!(rendered.detail, "요청이 올바르지 않습니다.");
    // No other language does, so only the message of the kind is left.
    let rendered = render_for(&["ja", "ko"], "ja", &error(builtin::TIMEOUT));
    assert_eq!(rendered.detail, Kind::InvalidArgument.default_message());
}

// A catalog that has no message and notes the languages that it is asked for `order-missing`.
struct Asked(Arc<Mutex<Vec<String>>>);

impl Catalog for Asked {
    fn message(
        &self,
        language: Language,
        key: &str,
        attribute: Option<&str>,
        _: &[(&str, Value<'_>)],
    ) -> Option<String> {
        if key == "order-missing" && attribute.is_none() {
            self.0.lock().unwrap().push(language.as_str().to_owned());
        }

        None
    }
}

// Returns the languages in which a render for `tag` looks for the message of a code, in order.
fn asked(supported: &[&str], tag: &str) -> Vec<String> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let language = Languages::new(supported).unwrap().for_tag(tag);

    let _ = Renderer::new()
        .with_catalog(Asked(Arc::clone(&asked)))
        .render(
            &error("order.missing"),
            &RenderContext::new().with_language(language),
        );

    asked.lock().unwrap().clone()
}

#[test]
fn a_language_then_its_parents_then_the_default_and_its_parents_stand_in() {
    // Chinese in Taiwan is traditional, so `zh-Hant` is one of its parents.
    assert_eq!(
        asked(&["en-US", "zh-TW"], "zh-TW"),
        ["zh-TW", "zh-Hant-TW", "zh-Hant", "zh", "en-US", "en"]
    );
    // A parent in another script does not stand in, as for a text.
    assert_eq!(
        asked(&["en", "zh-Hans-TW", "zh-TW"], "zh-Hans-TW"),
        ["zh-Hans-TW", "zh-Hans", "zh", "en"]
    );
}

// Rewording the value of one of kelson's messages replaces its help in that language too.
#[test]
fn rewording_a_message_of_kelson_replaces_its_help() {
    // Korean has the new value, so kelson's Korean help goes, and English stands in for it.
    assert_eq!(
        worded("ko", builtin::UNAUTHENTICATED),
        pair("로그인해 주세요.", "Sign in and try again.")
    );
    // In the default language nothing is left.
    assert_eq!(
        worded("en", builtin::DRAINING),
        ("The server is going away.".to_owned(), None)
    );
    // Rewording the help alone keeps kelson's value.
    assert_eq!(
        worded("en", builtin::RATE_LIMITED),
        pair("Too many requests.", "Slow down.")
    );
}

// The public message and help that an error of kelson carries are kelson's English for it.
#[test]
fn an_error_of_kelson_keeps_its_own_english() {
    let specific = error(builtin::INVALID_REQUEST)
        .with_public_message("The query parameters are not valid.")
        .with_help("Check the query.");
    let without_own = error(builtin::INVALID_REQUEST);

    for supported in [["en", "ko"], ["ko", "en"]] {
        let rendered = render_for(&supported, "en", &specific);
        assert_eq!(rendered.detail, "The query parameters are not valid.");
        assert_eq!(rendered.help.as_deref(), Some("Check the query."));
        assert_eq!(language(&rendered), None);

        let rendered = render_for(&supported, "en", &without_own);
        assert_eq!(rendered.detail, "The request is malformed.");
        assert_eq!(rendered.help.as_deref(), Some("Check the request format."));
        assert_eq!(language(&rendered), Some("en"));

        // Another language has kelson's translation.
        let rendered = render_for(&supported, "ko", &specific);
        assert_eq!(rendered.detail, "요청 형식이 올바르지 않습니다.");
        assert_eq!(rendered.help.as_deref(), Some("요청 형식을 확인해 주세요."));
    }
}

// A catalog that words `kelson.invalid_request` anew.
struct Reworded;

impl Catalog for Reworded {
    fn message(
        &self,
        _: Language,
        key: &str,
        attribute: Option<&str>,
        _: &[(&str, Value<'_>)],
    ) -> Option<String> {
        (key == "kelson-invalid_request" && attribute.is_none()).then(|| "Reworded.".to_owned())
    }
}

// The one code serves several statuses, and the request of a 405 or a 415 need not be malformed.
#[test]
fn an_invalid_request_is_worded_for_its_status() {
    for (status, tag, detail, help) in [
        (
            405,
            "en",
            "The request method is not allowed.",
            "Check the request method.",
        ),
        (
            405,
            "ko",
            "허용되지 않는 요청 메서드입니다.",
            "요청 메서드를 확인해 주세요.",
        ),
        (
            415,
            "en",
            "The request content type is not supported.",
            "Check the Content-Type header.",
        ),
        (
            415,
            "ko",
            "지원하지 않는 콘텐츠 형식입니다.",
            "Content-Type 헤더를 확인해 주세요.",
        ),
    ] {
        let error = error(builtin::INVALID_REQUEST).with_status(status);

        let rendered = render(tag, &error);
        assert_eq!(rendered.detail, detail);
        assert_eq!(rendered.help.as_deref(), Some(help));

        // A catalog that words the code anew does so for every status.
        let language = Languages::new([tag]).unwrap().default_language();
        let rendered = Renderer::new()
            .with_catalog(Reworded)
            .render(&error, &RenderContext::new().with_language(language));
        assert_eq!(rendered.detail, "Reworded.");
        assert_eq!(rendered.help, None);
    }
}

#[test]
fn an_error_of_the_application_shows_its_own_text_only_without_a_translation() {
    let missing = error("order.missing")
        .with_public_message("original")
        .with_help("original help");

    let rendered = render("ko", &missing);
    assert_eq!(rendered.detail, "original");
    assert_eq!(rendered.help.as_deref(), Some("original help"));
    assert_eq!(language(&rendered), None);
    // The title is kelson's, which the application can word anew too.
    assert_eq!(render("ko", &missing.with_status(404)).title, "없음");
}

#[test]
fn public_errors_without_a_message_use_the_translated_kind_message() {
    let missing = Error::new(Kind::NotFound, "order.missing");
    let korean = Languages::new(["ko"]).unwrap().default_language();

    let rendered = Renderer::new().render(&missing, &RenderContext::new().with_language(korean));

    assert_eq!(rendered.detail, "요청한 리소스를 찾을 수 없습니다.");
    assert_eq!(rendered.title, "찾을 수 없음");
    assert_eq!(language(&rendered), Some("ko"));
}

#[test]
fn violations_are_translated_by_their_own_code_and_arguments() {
    let mut violations = Violations::new();
    violations.push_error("/qty", error("order.qty_too_large").arg("max", 99));
    violations.push(Violation::new("/note", "order.note").with_detail("Note too long"));
    violations.push_error(
        "/body",
        error(builtin::INVALID_REQUEST).with_public_message("Own text."),
    );
    let error = Error::from(violations);

    let korean = render("ko", &error);
    assert_eq!(
        korean.help.as_deref(),
        Some("응답에 표시된 항목을 수정해 주세요.")
    );

    let detail = |rendered: Rendered| -> Vec<String> {
        let violations = rendered.violations.unwrap();

        violations
            .iter()
            .map(|violation| violation.detail.clone().unwrap())
            .collect()
    };

    assert_eq!(
        detail(korean),
        [
            "99 이하여야 합니다.",
            "Note too long",
            "요청 형식이 올바르지 않습니다."
        ]
    );
    assert_eq!(
        detail(render("en", &error)),
        ["At most 99.", "Note too long", "Own text."]
    );
}

#[test]
fn unicode_escapes_are_shown_and_literal_text_stays() {
    assert_eq!(render("ko", &error("order.text")).detail, r"\u한 \u한 가");
}

#[test]
fn numbers_keep_every_digit_and_choose_branches() {
    let id = |value: &str| render("en", &error("order.id").arg("id", value).arg("port", 8080));
    assert_eq!(id("o-1").detail, "ID o-1 on port 8080");
    let largest = error("order.id").arg("id", u64::MAX).arg("port", 8080);
    assert_eq!(
        render("en", &largest).detail,
        "ID 18446744073709551615 on port 8080"
    );
    // Integers that an f64 cannot hold keep every digit.
    for value in [9_007_199_254_740_993_i64, -9_007_199_254_740_993] {
        let exact = error("order.id").arg("id", value).arg("port", 8080);
        assert_eq!(
            render("en", &exact).detail,
            format!("ID {value} on port 8080")
        );
    }

    let detail = |error: Error| render("en", &error).detail;
    assert_eq!(
        detail(error("order.price").arg("price", -1_234_567.25)),
        "-1,234,567.25"
    );

    // `\u0074rue` is `true`.
    let grouped = error("order.price").arg("price", 1234);
    assert_eq!(render("ko", &grouped).detail, "1,234");

    let count = |value: f64| detail(error("order.count").arg("count", value));
    // Both an error argument and a literal passed to a term can select a decimal branch.
    assert_eq!(count(1.5), "fractional match");
    assert_eq!(detail(error("order.share")), "one and a half");

    for (value, expected) in [
        (0, "empty"),
        (1, "one item"),
        (1234, "exact match"),
        (12345, "12,345 items"),
    ] {
        assert_eq!(detail(error("order.count").arg("count", value)), expected);
    }
}

// A Fluent variable holds a boolean, an array or an object as the text of its JSON.
#[test]
fn translations_show_booleans_arrays_and_objects_as_text() {
    let limits = BTreeMap::from([("max", Some(3)), ("min", None)]);
    let item = error("order.item")
        .arg("strict", false)
        .arg("allowed", ["a", "b"]);
    let mut violations = Violations::new();
    violations.push_error("/items/0", item);
    let blocked = error("order.blocked")
        .arg("retryable", true)
        .arg("items", [1, 2])
        .arg("limits", &limits)
        .arg("names", ["o-1"])
        .arg("big", u64::MAX)
        .arg("ratio", 0.5)
        .arg("owner", Some("kim"))
        .with_violations(violations);

    let rendered = render("en", &blocked);

    assert_eq!(
        rendered.detail,
        r#"true [1,2] {"max":3,"min":null} ["o-1"] 18446744073709551615 0.5 kim"#
    );
    assert_eq!(rendered.help.as_deref(), Some("retry [1,2]"));
    let violations = rendered.violations.unwrap();
    assert_eq!(
        violations.iter().next().unwrap().detail.as_deref(),
        Some(r#"false ["a","b"]"#)
    );

    // A missing value leaves the variable unresolved, so the public message is used.
    let gap = error("order.gap")
        .arg("note", None::<&str>)
        .with_public_message("no note");
    assert_eq!(render("en", &gap).detail, "no note");
}
