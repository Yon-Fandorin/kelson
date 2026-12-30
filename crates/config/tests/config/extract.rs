//! All the settings read as one type with `Settings::extract`.

use std::{collections::BTreeMap, fs};

use kelson_config::{
    serde::{Deserialize, Serialize},
    validator::{Validate, ValidationError},
};
use serde_json::json;
use tempfile::TempDir;

use crate::{
    fixtures::{MAX_ORDERS_VARIABLE, Shop, Store, Untyped},
    support::isolated,
};

#[derive(Debug, Deserialize, Validate)]
struct AppConfig {
    #[validate(nested)]
    shop: Shop,
    tools: Tools,
}

// A type without rules has no `Validate`.
#[derive(Debug, Deserialize)]
struct Tools {
    shell: bool,
    retries: u8,
}

#[test]
fn every_layer_reads_into_one_type() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("kelson.toml"),
        "shop.max_orders = 1\ntools.retries = '${RETRIES}'\n",
    )
    .unwrap();

    let settings = isolated(&dir)
        .default_value("shop.max_orders", 10)
        .default_value("tools.shell", false)
        .environment([
            (MAX_ORDERS_VARIABLE, "50"),
            ("KELSON__SHOP__LABEL", "0012"),
            ("RETRIES", "3"),
        ])
        .override_value("tools.shell", true)
        .load()
        .unwrap();

    let config = settings.extract::<AppConfig>().unwrap();
    assert_eq!(config.value.shop.max_orders, 50);
    assert_eq!(config.value.shop.label.as_deref(), Some("0012"));
    assert_eq!(config.value.tools.retries, 3);
    assert!(config.value.tools.shell);
    assert!(config.warnings.is_empty());
}

#[test]
fn empty_top_level_values_clear_optional_fields_but_keep_lower_tables() {
    #[derive(Deserialize, Serialize, Validate)]
    struct App {
        port: Option<u16>,
        server: Option<Server>,
    }

    #[derive(Deserialize, Serialize)]
    struct Server {
        host: Option<String>,
    }

    let dir = TempDir::new().unwrap();
    let base = || isolated(&dir).default_value("port", 8080);
    let empty = App {
        port: None,
        server: None,
    };

    for config in [
        base().parsed_file("app", empty),
        base().parsed_file("app.json", json!({ "port": null, "server": null })),
        #[cfg(feature = "yaml")]
        base().file_text("app.yaml", "port: ~\nserver:\n"),
    ] {
        let settings = config.load().unwrap();
        let app = settings.extract::<App>().unwrap().value;
        assert_eq!(app.port, None);
        assert!(app.server.is_none());
        assert_eq!(
            settings.section::<Untyped>("server").unwrap().value.value,
            json!({})
        );

        let settings = config
            .default_value("server.host", "localhost")
            .load()
            .unwrap();
        let app = settings.extract::<App>().unwrap().value;
        assert_eq!(app.server.unwrap().host.as_deref(), Some("localhost"));
    }

    let settings = base().file_text("app.toml", "[server]").load().unwrap();
    let app = settings.extract::<App>().unwrap().value;
    assert!(app.server.is_some());
}

#[test]
fn errors_inside_name_the_full_key_and_line() {
    let dir = TempDir::new().unwrap();
    for (retries, max_orders, expected) in [
        ("'x'", "1", "app.toml:3 (tools.retries): wrong type"),
        (
            "1",
            "0",
            "app.toml:6 (shop.max_orders): outside the allowed range",
        ),
    ] {
        let text = format!(
            "[tools]\nshell = true\nretries = {retries}\n\n[shop]\nmax_orders = {max_orders}\n"
        );
        let settings = isolated(&dir).file_text("app.toml", &text).load().unwrap();
        let error = settings.extract::<AppConfig>().unwrap_err();
        assert_eq!(error.to_string(), expected);
    }
}

#[test]
fn unknown_keys_warn_at_any_depth_unless_the_type_denies_them() {
    #[derive(Debug, Deserialize, Validate)]
    #[serde(deny_unknown_fields)]
    struct Strict {
        #[validate(nested)]
        shop: Shop,
    }

    let dir = TempDir::new().unwrap();
    let text = "extra = 1\n[shop]\nmax_orders = 1\ntypo = 1\n[tools]\nshell = true\nretries = 1\n";
    let settings = isolated(&dir).file_text("app.toml", text).load().unwrap();

    let config = settings.extract::<AppConfig>().unwrap();
    let warnings: Vec<_> = config.warnings.iter().map(ToString::to_string).collect();
    assert_eq!(
        warnings,
        [
            "app.toml:1 (extra): unknown key",
            "app.toml:4 (shop.typo): unknown key",
        ]
    );

    let error = settings.extract::<Strict>().unwrap_err();
    assert_eq!(error.to_string(), "app.toml:1 (extra): unknown key");
}

#[test]
fn a_rule_of_the_whole_type_names_the_source_of_all_settings() {
    #[derive(Debug, Deserialize, Validate)]
    #[validate(schema(function = "reject_shell"))]
    struct Guarded {
        tools: Tools,
    }

    fn reject_shell(guarded: &Guarded) -> Result<(), ValidationError> {
        if guarded.tools.shell {
            return Err(ValidationError::new("shell"));
        }

        Ok(())
    }

    let dir = TempDir::new().unwrap();
    let text = "[tools]\nshell = true\nretries = 1\n";
    let config = isolated(&dir).file_text("app.toml", text);
    let settings = config.load().unwrap();
    let error = settings.extract::<Guarded>().unwrap_err();
    assert_eq!(error.to_string(), "app.toml: validation failed");

    let settings = config.override_value("tools.retries", 2).load().unwrap();
    let error = settings.extract::<Guarded>().unwrap_err();
    assert_eq!(error.to_string(), "merged settings: validation failed");
}

#[test]
fn a_wrong_type_at_the_top_names_the_source_of_the_whole_table() {
    let dir = TempDir::new().unwrap();
    for (config, origin, line) in [
        (isolated(&dir).file_text("app.toml", ""), "app.toml", None),
        (isolated(&dir).default_value("port", 1), "defaults", None),
        #[cfg(feature = "json")]
        (
            isolated(&dir).file_text("app.json", "\n{}"),
            "app.json",
            Some(2),
        ),
    ] {
        let settings = config.load().unwrap();
        let error = settings.extract::<Vec<Store>>().unwrap_err();
        assert_eq!(error.reason, "wrong type");
        assert_eq!(error.key, "");
        assert_eq!(error.origin, origin);
        assert_eq!(error.line, line);
    }
}

#[test]
fn arrays_and_maps_at_the_top_report_the_place_that_a_section_does() {
    #[derive(Debug, Deserialize, Validate)]
    struct Chain {
        #[validate(nested)]
        stores: Vec<Store>,
    }

    #[derive(Debug, Deserialize, Validate)]
    struct Regions {
        #[validate(nested)]
        regions: BTreeMap<String, Store>,
    }

    let dir = TempDir::new().unwrap();
    let text = "stores = [\n  { name = 'ok' },\n  { name = 'x' },\n]\n";
    let settings = isolated(&dir).file_text("app.toml", text).load().unwrap();
    let error = settings.extract::<Chain>().unwrap_err();
    assert_eq!(error.collection.as_deref(), Some("stores"));
    assert_eq!(error.key, "stores.1.name");
    assert_eq!(error.line, Some(1));
    assert_eq!(error, settings.section::<Vec<Store>>("stores").unwrap_err());

    let text = "regions.west.name = 'x'\n";
    let settings = isolated(&dir).file_text("app.toml", text).load().unwrap();
    let error = settings.extract::<Regions>().unwrap_err();
    assert_eq!(error.to_string(), "app.toml:1 (regions): validation failed");
}
