use std::fs;

use kelson_config::FileFormat;
use serde_json::json;
use tempfile::TempDir;

use super::fixtures::{error_of, load, section_of};
use crate::{
    fixtures::Shop,
    support::{MARKER, assert_redacted, isolated},
};

#[test]
fn a_yaml_diagnostic_gives_the_line_where_its_key_or_item_is_written() {
    let text = "# Orders\nshop:\n  max_orders: x\n";
    assert_eq!(
        error_of(text).to_string(),
        "app.yaml:3 (shop.max_orders): wrong type"
    );

    let text = "shop:\n  max_orders: 1\n  stores:\n    - name: ok\n    - name:\n        north\n";
    let settings = load(text).unwrap();
    for (path, line) in [
        (&[][..], 1),
        (&["max_orders"], 2),
        (&["stores"], 3),
        (&["stores", "1"], 5),
        (&["stores", "1", "name"], 5),
    ] {
        let diagnostic = settings.diagnostic("shop", path, "unavailable");
        assert_eq!(diagnostic.line, Some(line), "{path:?}");
    }

    // An alias and a merge key give the lines of the anchored text.
    for text in [
        "defaults: &d\n  max_orders: x\nshop: *d\n",
        "defaults: &d\n  max_orders: x\nshop:\n  <<: *d\n",
    ] {
        assert_eq!(error_of(text).line, Some(2), "{text}");
    }

    let text = "name: &n\n  name: ok\nshop:\n  max_orders: 1\n  stores: [*n]\n";
    let settings = load(text).unwrap();
    let diagnostic = settings.diagnostic("shop", &["stores", "0"], "unavailable");
    assert_eq!(diagnostic.line, Some(2));
}

#[test]
fn a_missing_yaml_key_points_to_its_mapping() {
    let text = "# Orders\nshop:\n  label: west\n";
    assert_eq!(
        error_of(text).to_string(),
        "app.yaml:2 (shop.max_orders): missing required key"
    );

    for item in ["{}", "~"] {
        let text = format!("shop:\n  max_orders: 3\n  stores:\n    - name: west\n    - {item}\n");
        assert_eq!(
            error_of(&text).to_string(),
            "app.yaml:5 (shop.stores.1.name): missing required key",
            "{item}"
        );
    }
}

#[test]
fn a_table_kept_under_an_empty_value_still_names_its_file_in_errors() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("app.yaml");
    fs::write(&path, "\nshop:\n  label: west\n").unwrap();
    fs::write(dir.path().join("app.test.yaml"), "shop: ~\n").unwrap();

    let config = isolated(&dir).file(&path).profile("test");
    let error = config.load().unwrap().section::<Shop>("shop").unwrap_err();
    assert_eq!(error.origin, path.display().to_string());
    assert_eq!(error.line, Some(2));
}

#[test]
fn a_named_format_keeps_the_path_and_line_in_diagnostics() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings");
    let text = "shop:\n  max_orders: x\n";
    fs::write(&path, text).unwrap();

    for config in [
        isolated(&dir).file(&path),
        isolated(&dir).file_text(&path, text),
    ] {
        let settings = config.format(FileFormat::Yaml).load().unwrap();
        let error = settings.section::<Shop>("shop").unwrap_err();
        assert_eq!(error.origin, path.display().to_string());
        assert_eq!(error.line, Some(2));
        assert_eq!(error.reason, "wrong type");
    }
}

#[test]
fn a_yaml_file_that_does_not_load_gives_the_line_where_it_stops() {
    for (text, line) in [
        ("a: 1\nb: 'x\n", 2),
        ("a: 1\nb: *nowhere\n", 2),
        ("a: 1\nport: {a: ${PORT}}\n", 2),
    ] {
        let error = error_of(text);
        assert_eq!(error.reason, "invalid YAML", "{text}");
        assert_eq!(error.line, Some(line), "{text}");
        assert_eq!(error.key, "", "{text}");
    }
}

#[test]
fn a_yaml_file_indented_with_a_tab_gives_the_line_of_the_tab() {
    for (text, line) in [
        ("a:\n\tb: 2\n", 2),
        ("a:\n\tb: 2\n\tc: 3\n", 2),
        // The parser places these where the plain value above the tab starts.
        ("shop:\n  name: x\n  max_orders: 1\n\tlabel: y\n", 4),
        ("shop:\n  max_orders: 1\n\n\n\tlabel: y\n", 5),
        ("shop:\n  - a\n\t- b\n", 3),
        ("a: b\n  c\n\t\n\td\n", 4),
        ("shop:\n  n: 1\n\t# c\n\tlabel: y\n", 4),
        ("shop:\r\n  name: x\r\n\tlabel: y\r\n", 3),
    ] {
        let error = error_of(text);
        assert_eq!(
            error.reason, "YAML does not allow tabs for indentation",
            "{text:?}"
        );
        assert_eq!(error.line, Some(line), "{text:?}");
    }
}

#[test]
fn a_yaml_key_without_the_space_after_its_colon_fails_without_the_rest() {
    for (text, key) in [
        (
            format!("shop: {{max_orders: 1, password:{MARKER}}}\n"),
            "shop.password",
        ),
        (format!("{{shop:{MARKER}}}\n"), "shop"),
    ] {
        let error = error_of(&text);
        assert_eq!(error.reason, "expected a space after the colon");
        assert_eq!(error.key, key);
        assert_eq!(error.line, Some(1));
        assert_redacted(&error);
    }

    // A quoted key is meant as written, and so is a key with a colon of its own.
    assert_eq!(
        section_of("s: {'a:b', \"c:d\": , e:f: 1, g:h: }\n"),
        json!({ "a:b": null, "c:d": null, "e:f": 1, "g:h": null })
    );
    assert_eq!(
        section_of("s:\n  http://a.com:\n    # timeout: 5\n  ::1 : ~\n"),
        json!({ "http://a.com": null, "::1": null })
    );
}

#[test]
fn a_yaml_diagnostic_hides_the_input() {
    for text in [
        format!("shop:\n  label: '{MARKER}\n"),
        format!("shop:\n  label: !vault {MARKER}\n"),
        // A password that starts with `!` and is not quoted is a tag, which the parser names.
        format!("shop:\n  label: !{MARKER}\n"),
        format!("shop:\n  max_orders: !!int {MARKER}\n"),
        format!("shop:\n  max_orders: {MARKER}\n"),
        format!("shop:\n  max_orders: *{MARKER}\n"),
        format!("- {MARKER}\n"),
        format!("a: 1\n---\nb: {MARKER}\n"),
    ] {
        assert_redacted(&error_of(&text));
    }
}
