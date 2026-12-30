//! The origin and key that errors and warnings report, without showing setting values.

use std::fs;

use kelson_config::{
    serde::{Deserialize, Serialize, Serializer, ser::Error as _},
    validator::Validate,
};
use tempfile::TempDir;

use crate::{
    fixtures::{MAX_ORDERS_VARIABLE, Shop},
    support::{MARKER, assert_redacted, isolated},
};

#[test]
fn decoding_and_validation_identify_the_winning_value() {
    let dir = TempDir::new().unwrap();
    let profile = dir.path().join("kelson.dev.toml");
    fs::write(&profile, "shop.max_orders = 0").unwrap();

    let config = isolated(&dir).environment([("KELSON_PROFILE", "dev")]);
    let settings = config.load().unwrap();
    let error = settings.section::<Shop>("shop").unwrap_err();
    assert_eq!(error.origin, profile.display().to_string());
    assert_eq!(error.key, "shop.max_orders");
    assert_eq!(error.reason, "outside the allowed range");

    let config = config.environment([("KELSON_PROFILE", "dev"), (MAX_ORDERS_VARIABLE, MARKER)]);
    let settings = config.load().unwrap();
    let error = settings.section::<Shop>("shop").unwrap_err();
    assert_eq!(error.origin, MAX_ORDERS_VARIABLE);
    assert_eq!(error.key, "shop.max_orders");
    assert_eq!(error.reason, "wrong type");
    assert_redacted(&error);

    let settings = config.override_value("shop.max_orders", 10).load().unwrap();
    assert_eq!(
        settings.section::<Shop>("shop").unwrap().value.max_orders,
        10
    );
}

#[test]
fn validation_of_an_absent_field_keeps_the_exact_path() {
    #[derive(Deserialize, Validate)]
    struct Contact {
        #[validate(required)]
        email: Option<String>,
    }

    let dir = TempDir::new().unwrap();
    let settings = isolated(&dir)
        .file_text("app.toml", "[contact]\n")
        .load()
        .unwrap();
    let error = settings.section::<Contact>("contact").unwrap_err();
    assert_eq!(
        error.to_string(),
        "merged settings (contact.email): missing required value"
    );
}

#[test]
fn nested_errors_and_ignored_fields_keep_indices_and_literal_keys() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    let config = isolated(&dir).default_value("shop.max_orders", 50);

    for (input, reason) in [("10", "wrong type"), ("'x'", "invalid length")] {
        let text = format!("shop.stores = [{{name='ok'}}, {{name={input}}}]");
        fs::write(&path, text).unwrap();
        let settings = config.load().unwrap();
        let error = settings.section::<Shop>("shop").unwrap_err();
        assert_eq!(error.origin, path.display().to_string());
        assert_eq!(error.key, "shop.stores.1.name");
        assert_eq!(error.reason, reason);
    }

    let text = r#"shop.stores = [{ name = "east", "a.b" = 7, zone = 1 }]"#;
    fs::write(&path, text).unwrap();
    let settings = config.load().unwrap();
    let shop = settings.section::<Shop>("shop").unwrap();
    assert_eq!(shop.warnings.len(), 2);
    assert_eq!(shop.warnings[0].origin, path.display().to_string());
    assert_eq!(shop.warnings[0].key, r#"shop.stores.0."a.b""#);
    assert_eq!(shop.warnings[1].key, "shop.stores.0.zone");
}

#[test]
fn warnings_and_debug_output_hide_values_even_for_debuggable_types() {
    let dir = TempDir::new().unwrap();
    let typo = "KELSON__SHOP__MAX_ORDER";
    let config = isolated(&dir)
        .environment([(typo, MARKER), ("TOKEN", MARKER)])
        .default_value("shop.label", "${TOKEN}")
        .default_value("shop.max_orders", 20);

    let settings = config.load().unwrap();
    let shop = settings.section::<Shop>("shop").unwrap();
    assert_eq!(shop.value.label.as_deref(), Some(MARKER));
    assert!(!format!("{config:?} {settings:?} {shop:?}").contains(MARKER));

    assert_eq!(shop.warnings.len(), 1);
    let warning = &shop.warnings[0];
    assert_eq!(warning.origin, typo);
    assert_eq!(warning.key, "shop.max_order");
    assert_eq!(warning.reason, "unknown key");
    assert_redacted(warning);
}

#[test]
fn section_typos_and_late_validation_keep_the_winning_origin() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("kelson.toml");
    fs::write(&file, r#"shop.stores = [{ "a.b" = "hidden" }]"#).unwrap();
    let typo = "KELSON__SHPO__LABEL";
    let settings = isolated(&dir)
        .default_value("shop.max_orders", 5)
        .environment([(typo, MARKER), (MAX_ORDERS_VARIABLE, "12")])
        .load()
        .unwrap();

    let warnings = settings.unknown_sections(&["shop"]);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].key, "shpo");
    assert_eq!(warnings[0].origin, typo);
    assert_eq!(warnings[0].reason, "unknown section");
    assert_redacted(&warnings[0]);
    assert!(settings.unknown_sections(&["shop", "shpo"]).is_empty());
    let unknown = settings.unknown_sections(&["Shop"]);
    let keys: Vec<_> = unknown.iter().map(|warning| warning.key.as_str()).collect();
    assert_eq!(keys, ["shop", "shpo"]);

    let limit = settings.diagnostic("shop", &["max_orders"], "over quota");
    assert_eq!(limit.origin, MAX_ORDERS_VARIABLE);
    assert_eq!(limit.key, "shop.max_orders");
    assert_eq!(limit.reason, "over quota");

    let nested = settings.diagnostic("shop", &["stores", "0", "a.b"], "unavailable");
    assert_eq!(nested.origin, file.display().to_string());
    assert_eq!(nested.key, r#"shop.stores.0."a.b""#);
    for path in [&[][..], &["missing"]] {
        let diagnostic = settings.diagnostic("shop", path, "unavailable");
        assert_eq!(diagnostic.origin, "merged settings");
    }
}

#[test]
fn separate_calls_in_one_layer_share_a_diagnostic_origin() {
    let dir = TempDir::new().unwrap();
    let defaults = isolated(&dir)
        .without_files()
        .default_value("shop.nested.a", 1)
        .default_value("shop.nested.b", 2)
        .load()
        .unwrap();
    let overrides = isolated(&dir)
        .without_files()
        .override_value("shop.nested.a", 1)
        .override_value("shop.nested.b", 2)
        .load()
        .unwrap();

    for (settings, origin) in [(defaults, "defaults"), (overrides, "overrides")] {
        for path in [&[][..], &["nested"]] {
            let diagnostic = settings.diagnostic("shop", path, "invalid combination");
            assert_eq!(diagnostic.origin, origin);
        }
    }
}

#[test]
fn environment_variables_keep_distinct_diagnostic_origins() {
    let dir = TempDir::new().unwrap();
    let a = "KELSON__SHOP__NESTED__A";
    let b = "KELSON__SHOP__NESTED__B";
    let settings = isolated(&dir)
        .without_files()
        .environment([(a, "1"), (b, "2")])
        .load()
        .unwrap();

    for (path, origin) in [
        (&[][..], "merged settings"),
        (&["nested"], "merged settings"),
        (&["nested", "a"], a),
        (&["nested", "b"], b),
    ] {
        let diagnostic = settings.diagnostic("shop", path, "invalid combination");
        assert_eq!(diagnostic.origin, origin);
    }
}

#[test]
fn strict_and_permissive_reads_share_values_but_keep_separate_diagnostics() {
    #[derive(Deserialize, Validate)]
    #[serde(deny_unknown_fields)]
    struct Strict {
        #[validate(range(min = 1))]
        max_orders: u16,
    }

    let dir = TempDir::new().unwrap();
    let config = isolated(&dir).default_value("shop.max_orders", 5);
    let settings = config.override_value("shop.extra", MARKER).load().unwrap();
    let error = settings.section::<Strict>("shop").unwrap_err();
    assert_eq!(error.origin, "overrides");
    assert_eq!(error.key, "shop.extra");
    assert_eq!(error.reason, "unknown key");
    assert_redacted(&error);

    let shop = settings.section::<Shop>("shop").unwrap();
    assert_eq!(shop.warnings, [error]);

    let settings = isolated(&dir).default_value("shop", [5]).load().unwrap();
    let error = settings.section::<Strict>("shop").unwrap_err();
    assert_eq!(error.key, "shop");
    assert_eq!(error.reason, "wrong type");
}

#[test]
fn failed_serialization_drops_the_original_message() {
    struct Rejected;

    impl Serialize for Rejected {
        fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(S::Error::custom(MARKER))
        }
    }

    let dir = TempDir::new().unwrap();
    let error = isolated(&dir)
        .default_value("shop.label", Rejected)
        .load()
        .unwrap_err();
    assert_eq!(error.origin, "defaults");
    assert_eq!(error.key, "shop.label");
    assert_eq!(error.reason, "cannot serialize setting");
    assert_redacted(&error);
}
