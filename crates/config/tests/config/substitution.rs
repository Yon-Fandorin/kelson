//! Replaces references in the winning value of each setting.

use std::fs;

use kelson_config::{Config, serde::Deserialize, validator::Validate};
use serde_json::json;
use tempfile::TempDir;

use crate::{
    fixtures::{MAX_ORDERS_VARIABLE, Shop, Text},
    support::isolated,
};

#[derive(Debug, Deserialize, Validate)]
struct Layers {
    file: String,
    variable: String,
    default: String,
    argument: String,
}

#[test]
fn substitution_visits_only_winning_strings_and_never_expands_replacements() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("kelson.toml"),
        r#"
        [shop]
        max_orders = "${UNSET}"
        stores = [{ name = "store-${EMPTY}${s3_Name}" }]
    "#,
    )
    .unwrap();

    let config = isolated(&dir).override_value("shop.max_orders", 5);
    let error = config.load().unwrap_err();
    assert!(error.origin.ends_with("kelson.toml"));
    assert_eq!(error.key, "shop.stores.0.name");
    assert_eq!(error.reason, "missing environment variable");

    let settings = config
        .environment([("EMPTY", ""), ("s3_Name", "${UNSET}")])
        .load()
        .unwrap();
    let shop = settings.section::<Shop>("shop").unwrap().value;
    assert_eq!(shop.stores.unwrap()[0].name, "store-${UNSET}");
}

#[test]
fn a_doubled_dollar_before_a_brace_is_a_literal_dollar() {
    let dir = TempDir::new().unwrap();
    let load = |text: &str, variables: &[(&str, &str)]| {
        let settings = isolated(&dir)
            .default_value("shop.max_orders", 1)
            .override_value("shop.label", text)
            .environment(variables.iter().copied())
            .load()
            .unwrap();

        settings.section::<Shop>("shop").unwrap().value.label
    };

    // These name no reference, so the variable makes no difference.
    for (text, expected) in [
        ("Hello $${NAME}", "Hello ${NAME}"),
        ("$${NAME} and $${NAME}", "${NAME} and ${NAME}"),
        ("$$$${NAME}", "$${NAME}"),
        ("$${", "${"),
        ("$${two words}", "${two words}"),
        ("$$ $NAME $$$", "$$ $NAME $$$"),
    ] {
        for variables in [&[][..], &[("NAME", "west")]] {
            assert_eq!(load(text, variables).as_deref(), Some(expected), "{text}");
        }
    }

    for (text, expected) in [
        ("$$${NAME}", "$west"),
        ("$$$$${NAME}", "$$west"),
        ("$${NAME}=${NAME}", "${NAME}=west"),
        ("$${${NAME}}", "${west}"),
        // Replacement text is not read again.
        ("${COPY}", "$${NAME}"),
    ] {
        let variables = [("NAME", "west"), ("COPY", "$${NAME}")];
        assert_eq!(load(text, &variables).as_deref(), Some(expected), "{text}");
    }

    // Sections that nothing extracts and `KELSON__` values follow the same rule.
    let settings = isolated(&dir)
        .default_value("unused.template", "$${UNSET}")
        .environment([
            ("KELSON__SHOP__LABEL", "$${UNSET}"),
            (MAX_ORDERS_VARIABLE, "1"),
        ])
        .load()
        .unwrap();
    let shop = settings.section::<Shop>("shop").unwrap().value;
    assert_eq!(shop.label.as_deref(), Some("${UNSET}"));
}

#[test]
fn a_higher_layer_stops_the_references_it_replaces() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("kelson.toml"),
        "section.value = '${UNSET:?not used} ${file:missing}'",
    )
    .unwrap();

    let settings = isolated(&dir)
        .default_value("section.value", "${UNSET}")
        .environment([("KELSON__SECTION__VALUE", "${NAME:-env}")])
        .load()
        .unwrap();
    let value = settings.section::<Text>("section").unwrap().value.value;
    assert_eq!(value, "env");
}

#[test]
fn without_references_every_layer_keeps_its_text() {
    let dir = TempDir::new().unwrap();
    // Each of these fails a load or changes with references.
    let text = "${NOPE} ${file:missing} $${x} ${";
    fs::write(
        dir.path().join("kelson.toml"),
        format!("section.file = '{text}'"),
    )
    .unwrap();

    let config = isolated(&dir)
        .environment([("KELSON__SECTION__VARIABLE", text)])
        .default_value("section.default", text)
        .override_value("section.argument", text)
        .without_references();

    let settings = config.load().unwrap();
    let section = settings.section::<Layers>("section").unwrap().value;
    for value in [
        &section.file,
        &section.variable,
        &section.default,
        &section.argument,
    ] {
        assert_eq!(value, text);
    }

    let parsed = isolated(&dir)
        .without_references()
        .parsed_file("app", json!({ "section": { "value": text } }));
    let text_file = isolated(&dir)
        .without_references()
        .file_text("app.toml", &format!("section.value = '{text}'"));
    for config in [parsed, text_file] {
        let settings = config.load().unwrap();
        let section = settings.section::<Text>("section").unwrap().value;
        assert_eq!(section.value, text);
    }
}

#[test]
fn without_references_a_number_or_boolean_takes_no_reference() {
    #[derive(Debug, Deserialize, Validate)]
    struct Number {
        #[expect(dead_code, reason = "only the decoding matters")]
        value: u16,
    }

    #[derive(Debug, Deserialize, Validate)]
    struct Flag {
        #[expect(dead_code, reason = "only the decoding matters")]
        value: bool,
    }

    let config = Config::new()
        .without_files()
        .environment([("PORT", "1")])
        .override_value("number.value", "${PORT}")
        .override_value("flag.value", "${PORT:-true}")
        .without_references();
    let settings = config.load().unwrap();

    let error = settings.section::<Number>("number").unwrap_err();
    assert_eq!(error.reason, "wrong type");
    let error = settings.section::<Flag>("flag").unwrap_err();
    assert_eq!(error.reason, "wrong type");
}
