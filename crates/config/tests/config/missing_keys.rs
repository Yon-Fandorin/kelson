//! Checks which table, file and line a diagnostic names when a section or key is missing.

use std::fs;

use kelson_config::{Config, serde::Deserialize, validator::Validate};
use serde_json::json;
use tempfile::TempDir;

use crate::{
    fixtures::{MAX_ORDERS_VARIABLE, Shop, Store},
    support::{MARKER, assert_redacted, isolated, load},
};

// A type whose required key is at the top level.
#[derive(Debug, Deserialize, Validate)]
struct Versioned {
    #[serde(rename = "version")]
    _version: u16,
}

#[expect(clippy::unwrap_used, reason = "a helper that only the tests call")]
fn versioned_error(config: Config) -> String {
    let settings = config.load().unwrap();

    settings.extract::<Versioned>().unwrap_err().to_string()
}

#[test]
fn a_missing_section_has_no_location_even_with_one_file() {
    let dir = TempDir::new().unwrap();
    let settings = isolated(&dir)
        .file_text("app.toml", "[shop]\n")
        .load()
        .unwrap();

    let missing = settings.section::<Shop>("absent").unwrap_err();
    assert_eq!(missing.origin, "merged settings");
    assert_eq!(missing.line, None);
    assert_eq!(missing.key, "absent");
    assert_eq!(missing.reason, "missing section");
}

#[test]
fn a_missing_field_needs_a_table_from_one_file_to_have_a_location() {
    let dir = TempDir::new().unwrap();
    let variable = ("KELSON__SHOP__LABEL", MARKER);
    for config in [
        isolated(&dir).default_value("shop.label", MARKER),
        isolated(&dir).override_value("shop.label", MARKER),
        isolated(&dir).environment([variable]),
        isolated(&dir)
            .file_text("app.toml", "[shop]\nstores = []\n")
            .environment([variable]),
    ] {
        let settings = config.load().unwrap();
        let error = settings.section::<Shop>("shop").unwrap_err();
        assert_eq!(error.origin, "merged settings");
        assert_eq!(error.line, None);
        assert_eq!(error.key, "shop.max_orders");
        assert_eq!(error.reason, "missing required key");
        assert_redacted(&error);
    }
}

#[test]
fn a_missing_key_points_to_the_table_that_needs_it() {
    let dir = TempDir::new().unwrap();
    for text in [
        "[shop]\nmax_orders = 3",
        "shop = { max_orders = 3 }",
        "shop.max_orders = 3",
        "[shop]",
    ] {
        let settings = load(&dir, &format!("# Orders\n\n{text}")).unwrap();
        let error = settings.section::<Store>("shop").unwrap_err();
        assert_eq!(
            error.to_string(),
            "app.toml:3 (shop.name): missing required key",
            "{text}"
        );
    }
}

#[test]
fn a_missing_key_in_an_array_points_to_the_element() {
    let dir = TempDir::new().unwrap();
    let text = "[shop]\n[[shop.stores]]\nname = 'west'\n\n[[shop.stores]]\n";
    let settings = isolated(&dir)
        .file_text("app.toml", text)
        .environment([(MAX_ORDERS_VARIABLE, "3")])
        .load()
        .unwrap();
    let error = settings.section::<Shop>("shop").unwrap_err();
    assert_eq!(error.key, "shop.stores.1.name");
    assert_eq!(error.origin, "app.toml");
    assert_eq!(error.line, Some(5));
    assert_eq!(error.collection, None);
    assert_eq!(error.reason, "missing required key");
}

#[test]
fn a_missing_key_in_a_quoted_table_keeps_each_key_part_intact() {
    #[derive(Deserialize, Validate)]
    struct App {
        #[serde(rename = "west.\"shop\"")]
        #[validate(nested)]
        shop: Store,
    }

    let dir = TempDir::new().unwrap();
    let text = "[west.shop]\nname = 'other'\n['west.\"shop\"']\n";
    let error = load(&dir, text).unwrap().extract::<App>().unwrap_err();
    assert_eq!(error.key, r#""west.\"shop\"".name"#);
    assert_eq!(error.origin, "app.toml");
    assert_eq!(error.line, Some(3));
    assert_eq!(error.reason, "missing required key");
}

#[test]
fn a_missing_key_with_a_dot_is_quoted() {
    #[derive(Debug, Deserialize, Validate)]
    struct Limits {
        #[serde(rename = "max.orders")]
        _max_orders: u16,
    }

    let dir = TempDir::new().unwrap();
    let settings = load(&dir, "[shop]\n").unwrap();
    let error = settings.section::<Limits>("shop").unwrap_err();
    assert_eq!(
        error.to_string(),
        r#"app.toml:1 (shop."max.orders"): missing required key"#
    );
}

#[test]
fn a_missing_key_does_not_point_to_an_array_in_place_of_its_table() {
    #[derive(Debug, Deserialize, Validate)]
    struct Checkout {
        #[serde(rename = "payment")]
        _payment: Payment,
    }

    #[derive(Debug, Deserialize)]
    #[serde(tag = "kind")]
    enum Payment {
        Cash,
    }

    let dir = TempDir::new().unwrap();
    let settings = load(&dir, "[shop]\npayment = []\n").unwrap();
    let error = settings.section::<Checkout>("shop").unwrap_err();
    assert_eq!(
        error.to_string(),
        "merged settings (shop.payment.kind): missing required key"
    );
}

#[test]
fn a_missing_key_in_a_parsed_file_has_a_name_but_no_line() {
    let dir = TempDir::new().unwrap();
    let settings = isolated(&dir)
        .parsed_file("shop.json", json!({"shop": {"label": MARKER}}))
        .load()
        .unwrap();
    let error = settings.section::<Shop>("shop").unwrap_err();
    assert_eq!(error.origin, "shop.json");
    assert_eq!(error.line, None);
    assert_eq!(error.key, "shop.max_orders");
    assert_eq!(error.reason, "missing required key");
    assert_redacted(&error);
}

#[test]
fn a_profile_must_supply_the_whole_table_to_locate_a_missing_key() {
    let dir = TempDir::new().unwrap();
    let base = dir.path().join("kelson.toml");
    let profile = dir.path().join("kelson.dev.toml");
    fs::write(&base, "[shop]\nlabel = 'west'\n").unwrap();
    let config = isolated(&dir).profile("dev");

    fs::write(&profile, "\n[shop]\nstores = []\n").unwrap();
    let settings = config.load().unwrap();
    let error = settings.section::<Shop>("shop").unwrap_err();
    assert_eq!(
        error.to_string(),
        "merged settings (shop.max_orders): missing required key"
    );

    fs::write(&profile, "\n[shop]\nlabel = 'east'\n").unwrap();
    let settings = config.load().unwrap();
    let error = settings.section::<Shop>("shop").unwrap_err();
    assert_eq!(error.origin, profile.display().to_string());
    assert_eq!(error.line, Some(2));
    assert_eq!(error.key, "shop.max_orders");
    assert_eq!(error.reason, "missing required key");
}

#[test]
fn a_missing_top_level_key_names_the_only_file_and_the_line_where_it_starts() {
    let dir = TempDir::new().unwrap();
    for (path, text, location) in [
        ("app.toml", "\n[shop]\nmax_orders = 3\n", "app.toml"),
        ("app.toml", "", "app.toml"),
        #[cfg(feature = "json")]
        (
            "app.json",
            "\u{feff}\n\n{\n  \"shop\": {}\n}\n",
            "app.json:3",
        ),
        #[cfg(feature = "json")]
        ("app.json", "\n{}", "app.json:2"),
        #[cfg(feature = "yaml")]
        ("app.yaml", "# App\n---\n\nshop: {}\n", "app.yaml:4"),
        #[cfg(feature = "yaml")]
        ("app.yaml", "\n{ shop: {} }\n", "app.yaml:2"),
        #[cfg(feature = "yaml")]
        ("app.yaml", "\n{}\n", "app.yaml:2"),
        #[cfg(feature = "yaml")]
        ("app.yaml", "", "app.yaml"),
        #[cfg(feature = "yaml")]
        ("app.yaml", "# Nothing yet\n", "app.yaml"),
    ] {
        assert_eq!(
            versioned_error(isolated(&dir).file_text(path, text)),
            format!("{location} (version): missing required key"),
            "{text:?}"
        );
    }

    for settings in [json!({"shop": {}}), json!({})] {
        assert_eq!(
            versioned_error(isolated(&dir).parsed_file("config", settings)),
            "config (version): missing required key"
        );
    }
}

#[test]
fn a_missing_top_level_key_names_a_file_on_disk_only_if_it_alone_can_take_it() {
    const VALUE: Option<&str> = Some("shop.max_orders = 3");
    const EMPTY: Option<&str> = Some("");

    for (base, profile, named) in [
        (VALUE, None, Some("kelson.toml")),
        (EMPTY, None, Some("kelson.toml")),
        (None, None, None),
        (VALUE, EMPTY, Some("kelson.toml")),
        (VALUE, VALUE, Some("kelson.dev.toml")),
        (EMPTY, VALUE, Some("kelson.dev.toml")),
        (None, EMPTY, Some("kelson.dev.toml")),
        (EMPTY, EMPTY, None),
        (VALUE, Some("tools.shell = true"), None),
    ] {
        let dir = TempDir::new().unwrap();
        for (name, text) in [("kelson.toml", base), ("kelson.dev.toml", profile)] {
            if let Some(text) = text {
                fs::write(dir.path().join(name), text).unwrap();
            }
        }

        let config = match profile {
            Some(_) => isolated(&dir).profile("dev"),
            None => isolated(&dir),
        };

        let origin = named.map_or_else(
            || "merged settings".to_owned(),
            |name| dir.path().join(name).display().to_string(),
        );

        assert_eq!(
            versioned_error(config),
            format!("{origin} (version): missing required key"),
            "{base:?} {profile:?}"
        );
    }

    let dir = TempDir::new().unwrap();
    for config in [
        isolated(&dir).optional_file("app.toml"),
        isolated(&dir).without_files(),
    ] {
        assert_eq!(
            versioned_error(config),
            "merged settings (version): missing required key"
        );
    }
}

#[test]
fn a_missing_top_level_key_uses_merged_settings_when_another_input_gives_a_value() {
    let dir = TempDir::new().unwrap();
    for text in ["", "shop.max_orders = 3"] {
        let file = || isolated(&dir).file_text("app.toml", text);
        for config in [
            file().default_value("tools.shell", true),
            file().default_value("shop.name", "main"),
            file().environment([("KELSON__TOOLS__SHELL", "true")]),
            file().override_value("tools.shell", true),
        ] {
            assert_eq!(
                versioned_error(config),
                "merged settings (version): missing required key",
                "{text:?}"
            );
        }
    }

    let config = isolated(&dir)
        .without_files()
        .default_value("tools.shell", true);
    assert_eq!(
        versioned_error(config),
        "merged settings (version): missing required key"
    );
}
