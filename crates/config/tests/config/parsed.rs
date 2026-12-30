//! Tables supplied by the application to `Config::parsed_file`.

use std::collections::HashMap;

use kelson_config::{
    Config,
    serde::{Deserialize, Serialize, Serializer, ser::Error as _},
    validator::Validate,
};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{
    fixtures::Untyped,
    support::{MARKER, assert_redacted, isolated},
};

#[test]
fn parsed_settings_are_a_table_or_nothing() {
    let dir = TempDir::new().unwrap();
    for settings in [json!(MARKER), json!(7), json!([MARKER])] {
        let error = isolated(&dir)
            .parsed_file("config.yaml", settings)
            .load()
            .unwrap_err();
        assert_eq!(error.origin, "config.yaml");
        assert_eq!(error.reason, "expected a table of settings");
        assert_redacted(&error);
    }

    // A parser gives these for a file that holds nothing.
    for settings in [Value::Null, json!({})] {
        let config = isolated(&dir).parsed_file("config.yaml", settings);
        assert!(config.load().is_ok());
    }

    assert!(isolated(&dir).parsed_file("config.yaml", ()).load().is_ok());

    struct Failing;

    impl Serialize for Failing {
        fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(S::Error::custom(MARKER))
        }
    }

    let error = isolated(&dir)
        .parsed_file("config.yaml", Failing)
        .load()
        .unwrap_err();
    assert_eq!(error.reason, "cannot serialize settings");
    assert_redacted(&error);
}

#[test]
fn an_empty_value_in_parsed_settings_keeps_a_table_of_the_defaults() {
    let dir = TempDir::new().unwrap();
    let config = |settings: Value| {
        isolated(&dir)
            .default_value("shop.limits.daily", 9)
            .default_value("shop.port", 80)
            .parsed_file("config", settings)
    };

    let section = |config: Config, name: &str| {
        let settings = config.load().unwrap();

        settings.section::<Untyped>(name).unwrap().value.value
    };

    let defaults = json!({ "limits": { "daily": 9 }, "port": 80 });
    for settings in [
        json!({ "shop": null }),
        json!({ "shop": { "limits": null } }),
    ] {
        assert_eq!(section(config(settings), "shop"), defaults);
    }

    // Only an empty value from a file reads as an empty table through `section`.
    assert_eq!(section(config(json!({ "web": null })), "web"), json!({}));
    let cleared = config(json!({})).override_value("shop", None::<u8>);
    assert_eq!(section(cleared, "shop"), Value::Null);

    // A value that is not a table is erased, as `override_value` erases any value.
    assert_eq!(
        section(
            config(json!({ "shop": { "limits": { "daily": null }, "port": null } })),
            "shop"
        ),
        json!({ "limits": { "daily": null }, "port": null })
    );
    let erased = config(json!({})).override_value("shop.limits", None::<u8>);
    assert_eq!(
        section(erased, "shop"),
        json!({ "limits": null, "port": 80 })
    );
}

#[test]
fn an_empty_value_gives_a_nested_section_its_defaults() {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Limits {
        daily: Option<u32>,
    }

    #[derive(Deserialize, Validate)]
    struct Section {
        limits: Limits,
        names: HashMap<String, u16>,
        extra: Option<Limits>,
    }

    let dir = TempDir::new().unwrap();
    let empty = json!({ "s": { "limits": null, "names": null, "extra": null } });
    let settings = isolated(&dir).parsed_file("config", empty).load().unwrap();
    let section = settings.section::<Section>("s").unwrap().value;

    assert_eq!(section.limits.daily, None);
    assert!(section.names.is_empty());
    assert!(section.extra.is_none());
}

#[test]
fn parsed_settings_nest_no_deeper_than_a_file() {
    let dir = TempDir::new().unwrap();
    // Returns a table of `keys` nested keys around `leaf`.
    let nested = |keys: usize, leaf: Value| (0..keys).fold(leaf, |value, _| json!({ "a": value }));
    let load = |settings: Value| {
        isolated(&dir)
            .parsed_file("config.yaml", settings)
            .load()
            .map(drop)
    };

    load(nested(32, json!(MARKER))).unwrap();
    load(nested(31, json!([]))).unwrap();

    // An array adds a level even when it is empty.
    for settings in [nested(33, json!(MARKER)), nested(32, json!([]))] {
        let error = load(settings).unwrap_err();
        assert_eq!(error.origin, "config.yaml");
        assert_eq!(error.reason, "settings nested too deeply");
        assert!(error.key.starts_with("a.a."), "{}", error.key);
        assert_redacted(&error);
    }

    // The key is the path to the value that is too deep, not to an earlier one.
    let settings = json!({ "a": { "b": 1 }, "c": [[nested(31, json!(1))]] });
    let error = load(settings).unwrap_err();
    assert!(error.key.starts_with("c.0.0."), "{}", error.key);
}

#[test]
fn parsed_settings_report_the_first_deep_key_in_key_order() {
    #[derive(Serialize)]
    struct Regions {
        west: Value,
        east: Value,
    }

    let deep = (0..32).fold(json!(1), |value, _| json!({ "a": value }));
    let regions = Regions {
        west: deep.clone(),
        east: deep,
    };

    let dir = TempDir::new().unwrap();
    let error = isolated(&dir)
        .parsed_file("regions", regions)
        .load()
        .unwrap_err();
    assert_eq!(error.key, format!("east{}", ".a".repeat(32)));
    assert_eq!(error.reason, "settings nested too deeply");
}
