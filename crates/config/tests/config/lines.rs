//! The line numbers that diagnostics give for the keys of a file.

use std::{collections::BTreeSet, fs};

use kelson_config::{Diagnostic, serde::Deserialize, validator::Validate};
use serde_json::json;
use tempfile::TempDir;

use crate::{
    fixtures::{MAX_ORDERS_VARIABLE, Shop},
    support::{MARKER, assert_redacted, isolated, load},
};

#[expect(clippy::panic, reason = "a helper that only the tests call")]
#[track_caller]
fn error_of(dir: &TempDir, text: &str) -> Diagnostic {
    let Err(error) = load(dir, text).and_then(|settings| settings.section::<Shop>("shop")) else {
        panic!("{text:?} was accepted");
    };

    error
}

#[test]
fn a_file_that_does_not_load_gives_the_line_where_it_stops() {
    let dir = TempDir::new().unwrap();
    for (text, line, reason) in [
        ("a = 1\nb = \"x\n", 2, "invalid TOML"),
        ("a = 1\n[b\n", 2, "invalid TOML"),
        ("a = 1\na = 2\n", 2, "invalid TOML"),
        // The file ends inside the string, on its second line.
        ("a = \"\"\"\nx\n", 2, "invalid TOML"),
        (
            &format!("a = 1\n{}b = 2", "a.".repeat(32)),
            2,
            "TOML nested too deeply",
        ),
    ] {
        let error = error_of(&dir, text);
        assert_eq!(error.line, Some(line), "{text}");
        assert_eq!(error.reason, reason, "{text}");
    }

    let error = error_of(&dir, "a = 1\n[shop]\nmax_orders = 99999999999999999999\n");
    assert_eq!(error.line, Some(3));
    assert_eq!(error.key, "shop.max_orders");
    assert_eq!(error.reason, "TOML number out of range");
}

#[test]
fn a_reference_that_fails_gives_the_line_of_its_value() {
    let dir = TempDir::new().unwrap();
    for (text, line) in [
        ("a = 1\n\n[shop]\nlabel = '${NOPE}'\n", 4),
        ("shop.stores = [\n  'a',\n  '${NOPE}',\n]\n", 3),
    ] {
        let error = error_of(&dir, text);
        assert_eq!(error.line, Some(line), "{text}");
        assert_eq!(error.reason, "missing environment variable", "{text}");
    }
}

#[test]
fn a_diagnostic_after_decoding_gives_the_line_of_its_key() {
    let dir = TempDir::new().unwrap();
    let text = "# Orders\n[shop]\nmax_orders = 'x'\n";
    assert_eq!(error_of(&dir, text).line, Some(3));

    let text = "[shop]\nmax_orders = 1\ntypo = 1\n\n[[shop.stores]]\nname = 'ok'\n\
                [[shop.stores]]\nname = 'north'\n";
    let settings = load(&dir, text).unwrap();
    let shop = settings.section::<Shop>("shop").unwrap();
    assert_eq!(shop.warnings[0].line, Some(3));

    for (path, line) in [
        (&[][..], 1),
        (&["max_orders"], 2),
        (&["stores"], 5),
        (&["stores", "1"], 7),
        (&["stores", "1", "name"], 8),
    ] {
        let diagnostic = settings.diagnostic("shop", path, "unavailable");
        assert_eq!(diagnostic.line, Some(line), "{path:?}");
    }
}

#[test]
fn empty_and_numeric_keys_keep_their_spelling_and_lines_in_key_order() {
    let dir = TempDir::new().unwrap();
    let settings = isolated(&dir)
        .default_value("west.enabled", true)
        .file_text("app.toml", "['']\nmax_orders = 1\n00 = 7\n0 = 8\n")
        .load()
        .unwrap();

    let sections = settings.unknown_sections(&[]);
    assert_eq!(sections[0].key, "\"\"");
    assert_eq!(sections[0].line, Some(1));
    let shop = settings.section::<Shop>("").unwrap();
    assert_eq!(shop.value.label, None);
    let warnings: Vec<_> = shop.warnings.iter().map(ToString::to_string).collect();
    assert_eq!(
        warnings,
        [
            "app.toml:4 (\"\".0): unknown key",
            "app.toml:3 (\"\".00): unknown key",
        ]
    );
}

#[test]
fn an_item_over_several_lines_has_the_line_where_it_starts() {
    let dir = TempDir::new().unwrap();
    let text = "[shop]\nstores = [\n  {\n    name = 'north',\n  },\n  \"\"\"\nsouth\"\"\",\n]\n";
    let settings = load(&dir, text).unwrap();

    for (position, line) in [("0", 3), ("1", 6)] {
        let diagnostic = settings.diagnostic("shop", &["stores", position], "unavailable");
        assert_eq!(diagnostic.line, Some(line), "{position}");
    }
}

#[test]
fn a_failure_in_a_collection_gives_the_line_of_the_array() {
    let dir = TempDir::new().unwrap();
    let text = "[shop]\nmax_orders = 1\nstores = [\n  { name = 'ok' },\n  { name = 'y' },\n]\n";
    let error = error_of(&dir, text);
    assert_eq!(error.collection.as_deref(), Some("shop.stores"));
    assert_eq!(error.key, "shop.stores.1.name");
    assert_eq!(error.line, Some(3));
}

#[test]
fn the_line_is_from_the_file_that_gave_the_value() {
    let dir = TempDir::new().unwrap();
    let base = dir.path().join("kelson.toml");
    let profile = dir.path().join("kelson.dev.toml");
    fs::write(&base, "[shop]\nmax_orders = 1\nlabel = 'base'\n").unwrap();
    fs::write(&profile, "\n\nshop.max_orders = 'x'\n").unwrap();
    let settings = isolated(&dir).profile("dev").load().unwrap();

    let error = settings.section::<Shop>("shop").unwrap_err();
    assert_eq!(error.origin, profile.display().to_string());
    assert_eq!(error.line, Some(3));
    let label = settings.diagnostic("shop", &["label"], "unavailable");
    assert_eq!(label.origin, base.display().to_string());
    assert_eq!(label.line, Some(3));
}

#[test]
fn a_file_named_like_an_override_keeps_its_own_lines() {
    let dir = TempDir::new().unwrap();
    let config = isolated(&dir).file_text("overrides", "shop.max_orders = 1\nshop.label = 'x'");
    let settings = config
        .override_value("shop.max_orders", "bad")
        .load()
        .unwrap();

    let error = settings.section::<Shop>("shop").unwrap_err();
    assert_eq!(error.origin, "overrides");
    assert_eq!(error.line, None);
    let label = settings.diagnostic("shop", &["label"], "bad label");
    assert_eq!(label.line, Some(2));
    let section = settings.diagnostic("shop", &[], "invalid combination");
    assert_eq!(section.origin, "merged settings");
}

#[test]
fn a_file_that_the_application_parsed_is_not_taken_for_an_override() {
    let dir = TempDir::new().unwrap();
    let settings = isolated(&dir)
        .parsed_file("overrides", json!({"shop": {"label": "x"}}))
        .override_value("shop.max_orders", 1)
        .load()
        .unwrap();

    assert_eq!(settings.setting_origin(&["shop", "label"]), None);
    let limit = settings.setting_origin(&["shop", "max_orders"]);
    assert_eq!(limit, Some("overrides"));
}

#[test]
fn a_variable_error_does_not_take_a_line_from_a_file_of_the_same_name() {
    let dir = TempDir::new().unwrap();
    let error = isolated(&dir)
        .file_text(MAX_ORDERS_VARIABLE, "shop.max_orders = 1")
        .environment([(MAX_ORDERS_VARIABLE, "${NOPE}")])
        .load()
        .unwrap_err();

    assert_eq!(error.origin, MAX_ORDERS_VARIABLE);
    assert_eq!(error.line, None);
}

#[test]
fn only_a_key_that_one_file_gave_has_a_line() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("kelson.toml"), "[shop]\nlabel = 'x'\n").unwrap();
    let config = isolated(&dir)
        .environment([(MAX_ORDERS_VARIABLE, MARKER)])
        .default_value("shop.stores", Vec::<String>::new());
    let settings = config.load().unwrap();

    let error = settings.section::<Shop>("shop").unwrap_err();
    assert_eq!(error.origin, MAX_ORDERS_VARIABLE);
    assert_eq!(error.line, None);
    assert_eq!(
        error.to_string(),
        format!("{MAX_ORDERS_VARIABLE} (shop.max_orders): wrong type")
    );
    assert_redacted(&error);

    for path in [&[][..], &["stores"], &["missing"]] {
        let diagnostic = settings.diagnostic("shop", path, "unavailable");
        assert_eq!(diagnostic.line, None, "{path:?}");
    }

    let overridden = isolated(&dir)
        .override_value("shop.label", "${NOPE}")
        .load()
        .unwrap_err();
    assert_eq!(overridden.line, None);

    let settings = load(&dir, "shop.label = 'x'\n").unwrap();
    let diagnostic = settings.diagnostic("shop", &["max_orders"], "missing required key");
    assert_eq!(diagnostic.origin, "merged settings");
    assert_eq!(diagnostic.line, None);
}

#[test]
fn the_line_follows_the_name_of_the_file() {
    let dir = TempDir::new().unwrap();
    let text = "[shop]\nmax_orders = 'x'\n";
    let error = error_of(&dir, text);
    assert_eq!(
        error.to_string(),
        "app.toml:2 (shop.max_orders): wrong type"
    );

    let error = error_of(&dir, "x = ");
    assert_eq!(error.to_string(), "app.toml:1: invalid TOML");

    #[derive(Deserialize, Validate, Debug)]
    struct Shops {
        #[validate(nested)]
        stores: BTreeSet<Named>,
    }

    #[derive(Deserialize, Validate, Debug, PartialEq, Eq, PartialOrd, Ord)]
    struct Named {
        #[validate(length(min = 2))]
        name: String,
    }

    let settings = load(&dir, "[shop]\n\nstores = [{ name = 'y' }]\n").unwrap();
    let error = settings.section::<Shops>("shop").unwrap_err();
    assert_eq!(
        error.to_string(),
        "app.toml:3 (shop.stores, validation path shop.stores.0.name): invalid length"
    );
}
