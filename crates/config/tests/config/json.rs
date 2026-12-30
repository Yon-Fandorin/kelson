//! Settings files in JSON: which paths are JSON, what values they hold and what a diagnostic says.

use std::fs;

use kelson_config::{Config, Diagnostic, FileFormat, Settings};
use serde_json::Value;
use tempfile::TempDir;

use crate::{
    fixtures::{Shop, Untyped},
    support::isolated,
};

fn load(path: &str, text: &str) -> Result<Settings, Diagnostic> {
    Config::new()
        .without_environment()
        .file_text(path, text)
        .load()
}

#[expect(clippy::panic, reason = "a helper that only the tests call")]
#[track_caller]
fn error_of(text: &str) -> String {
    let settings = load("app.json", text);
    let Err(error) = settings.and_then(|settings| settings.section::<Shop>("shop")) else {
        panic!("{text:?} was accepted");
    };

    error.to_string()
}

#[test]
fn a_json_extension_or_format_reads_the_file_and_its_profile_file_as_json() {
    for (name, profile_name, format) in [
        ("app.json", "app.test.json", None),
        ("APP.JSON", "APP.test.JSON", None),
        ("app", "app.test", Some(FileFormat::Json)),
    ] {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(name);
        fs::write(
            &path,
            "{\n\t\"shop\": {\"max_orders\": 2, \"label\": \"base\"}\n}\n",
        )
        .unwrap();
        // Some Windows editors start a file with a byte order mark.
        let profile = "\u{feff}{\"shop\": {\"label\": \"profile\"}}";
        fs::write(dir.path().join(profile_name), profile).unwrap();

        let mut config = isolated(&dir).file(&path).profile("test");
        if let Some(format) = format {
            config = config.format(format);
        }

        let settings = config.load().unwrap();
        let shop = settings.section::<Shop>("shop").unwrap().value;
        assert_eq!(shop.max_orders, 2, "{name}");
        assert_eq!(shop.label.as_deref(), Some("profile"), "{name}");
    }
}

#[test]
fn json_values_keep_what_the_file_holds() {
    let text = r#"{"s": {
        "text": "a\/\u00e9\uD83D\uDE00\n\u007f", "digits": "007", "word": "true", "k\u0065y": {"<<": {}},
        "low": -9223372036854775808, "high": 18446744073709551615, "float": -1.5e2, "whole": 1.0,
        "list": [1, [true, false], null], "none": null
    }}"#;
    let settings = load("app.json", text).unwrap();
    let section = settings.section::<Untyped>("s").unwrap().value.value;

    let expected: Value = serde_json::from_str(text).unwrap();
    assert_eq!(section, expected["s"]);
}

#[test]
fn a_json_diagnostic_gives_the_line_and_the_key() {
    for (text, expected) in [
        ("", "app.json:1: invalid JSON"),
        ("{\n  \"shop\": {},\n}", "app.json:3: invalid JSON"),
        ("{\n  \"shop\": {}\n", "app.json:2: invalid JSON"),
        ("\n[1]", "app.json:2: expected a JSON object"),
        (
            "{\n  \"shop\": {\n    \"max_orders\": \"x\"\n  }\n}",
            "app.json:3 (shop.max_orders): wrong type",
        ),
        (
            "{\"shop\": {\"max_orders\": 1, \"stores\": [\n  {\"name\": \"ok\"},\n  {\"name\": 1}\n]}}",
            "app.json:3 (shop.stores.1.name): wrong type",
        ),
        (
            "{\"shop\": {\n  \"label\": \"a\",\n  \"l\\u0061bel\": \"b\"\n}}",
            "app.json:3 (shop.label): duplicate key",
        ),
        (
            "{\"shop\": {\n  \"max_orders\": 1e999\n}}",
            "app.json:2 (shop.max_orders): JSON number out of range",
        ),
        (
            "{\"shop\": {\n  \"max_orders\": 18446744073709551616\n}}",
            "app.json:2 (shop.max_orders): JSON number out of range",
        ),
        (
            "{\"shop\": {\n  \"label\": \"\\uD83D\"\n}}",
            "app.json:2 (shop.label): invalid JSON",
        ),
    ] {
        assert_eq!(error_of(text), expected, "{text}");
    }
}

#[test]
fn a_json_setting_can_be_32_levels_deep() {
    let nested = |levels: usize| format!("{{\"a\": {}{}}}", "[".repeat(levels), "]".repeat(levels));
    load("app.json", &nested(31)).unwrap();

    // The syntax check reads text of any depth without recursion.
    for levels in [32, 100_000] {
        let error = load("app.json", &nested(levels)).unwrap_err();
        assert_eq!(error.reason, "JSON nested too deeply", "{levels}");
        assert_eq!(error.line, Some(1), "{levels}");
    }
}
