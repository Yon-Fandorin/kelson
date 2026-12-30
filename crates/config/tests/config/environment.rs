//! Checks variable names, typed values and the environment supplied to each builder.

#[cfg(any(unix, windows))]
use std::ffi::OsString;
use std::fs;
#[cfg(unix)]
use std::os::unix::ffi::OsStringExt;
#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;

use kelson_config::{Config, serde::Deserialize, validator::Validate};
use tempfile::TempDir;

#[cfg(any(unix, windows))]
use crate::support::{MARKER, assert_redacted};
use crate::{
    fixtures::{MAX_ORDERS_VARIABLE, Shop},
    support::isolated,
};

#[test]
fn the_field_type_decides_how_a_variable_reads() {
    #[derive(Debug, Deserialize)]
    enum Version {
        #[serde(rename = "2")]
        Two,
    }

    #[derive(Deserialize, Validate)]
    struct Values {
        offset: i64,
        enabled: bool,
        ratio: f64,
        zero: f64,
        ceiling: f64,
        serial: u64,
        label: String,
        flag: Option<String>,
        grouped: String,
        padded: String,
        initial: char,
        version: Version,
        escaped: String,
        single_quoted: String,
    }

    let dir = TempDir::new().unwrap();
    let variables = [
        ("OFFSET", "-5"),
        ("ENABLED", "false"),
        ("RATIO", "0.5"),
        ("ZERO", "-0"),
        ("CEILING", "inf"),
        // This value is one past `i64::MAX`.
        ("SERIAL", "9223372036854775808"),
        ("LABEL", "0012"),
        ("FLAG", "true"),
        ("GROUPED", "1_000"),
        ("PADDED", "+5"),
        ("INITIAL", "7"),
        ("VERSION", "2"),
        ("ESCAPED", r#""a\tb""#),
        // Only double quotes are read as a TOML string.
        ("SINGLE_QUOTED", "'west'"),
    ]
    .map(|(name, value)| (format!("KELSON__VALUES__{name}"), value));
    // Without references, a variable is still read with the type of its field.
    for config in [isolated(&dir), isolated(&dir).without_references()] {
        let settings = config.environment(variables.clone()).load().unwrap();
        let values = settings.section::<Values>("values").unwrap().value;

        assert_eq!(values.offset, -5);
        assert!(!values.enabled);
        assert_eq!(values.ratio, 0.5);
        assert_eq!(values.zero.to_bits(), (-0.0_f64).to_bits());
        assert!(values.ceiling.is_infinite());
        assert_eq!(values.serial, 9_223_372_036_854_775_808);
        assert_eq!(values.label, "0012");
        assert_eq!(values.flag.as_deref(), Some("true"));
        assert_eq!(values.grouped, "1_000");
        assert_eq!(values.padded, "+5");
        assert_eq!(values.initial, '7');
        assert!(matches!(values.version, Version::Two));
        assert_eq!(values.escaped, "a\tb");
        assert_eq!(values.single_quoted, "'west'");
    }
}

#[test]
fn a_variable_that_does_not_fit_its_field_fails() {
    #[derive(Debug, Deserialize, Validate)]
    struct Number {
        #[expect(dead_code, reason = "only the failure matters")]
        value: u16,
    }

    #[derive(Debug, Deserialize, Validate)]
    struct Ratio {
        #[expect(dead_code, reason = "only the failure matters")]
        value: f64,
    }

    let dir = TempDir::new().unwrap();
    let name = "KELSON__S__VALUE";
    let load = |text: &str| {
        isolated(&dir)
            .environment([(name, text), ("SUFFIX", "0")])
            .load()
            .unwrap()
    };

    // Quotes make a string, and only a whole reference is read with the type of its field.
    for text in [r#""5""#, "1_000", "true", "1.5", "80${SUFFIX}"] {
        let error = load(text).section::<Number>("s").unwrap_err();
        assert_eq!(
            (error.origin.as_str(), error.key.as_str()),
            (name, "s.value")
        );
        assert_eq!(error.reason, "wrong type", "{text}");
    }

    for text in ["1e999", r#""0.5""#] {
        let error = load(text).section::<Ratio>("s").unwrap_err();
        assert_eq!(error.reason, "wrong type", "{text}");
    }

    let error = load("65536").section::<Number>("s").unwrap_err();
    assert_eq!(error.reason, "invalid value");
}

#[test]
fn a_reader_that_names_no_type_takes_a_variable_as_an_integer_boolean_or_string() {
    #[derive(Deserialize)]
    struct Loose {
        count: serde_json::Value,
        enabled: serde_json::Value,
        ratio: serde_json::Value,
        padded: serde_json::Value,
        brackets: serde_json::Value,
        spaces: serde_json::Value,
    }

    #[derive(Deserialize, Validate)]
    struct Buffered {
        #[serde(flatten)]
        loose: Loose,
    }

    let dir = TempDir::new().unwrap();
    let variables = [
        ("COUNT", "12"),
        ("ENABLED", "true"),
        ("RATIO", "0.5"),
        ("PADDED", "0012"),
        ("BRACKETS", "[ ]"),
        ("SPACES", " west "),
    ]
    .map(|(name, value)| (format!("KELSON__S__{name}"), value));
    let settings = isolated(&dir).environment(variables).load().unwrap();
    let loose = settings.section::<Buffered>("s").unwrap().value.loose;

    assert_eq!(loose.count, serde_json::json!(12));
    assert_eq!(loose.enabled, serde_json::json!(true));
    assert_eq!(loose.ratio, serde_json::json!("0.5"));
    assert_eq!(loose.padded, serde_json::json!(12));
    assert_eq!(loose.brackets, "[ ]");
    assert_eq!(loose.spaces, " west ");
}

#[test]
fn a_variable_text_stands_only_for_the_value_that_it_set() {
    #[derive(Debug, Deserialize, Validate)]
    struct Labels {
        first: String,
        second: String,
    }

    let dir = TempDir::new().unwrap();
    let with_variables = |variables: &[(&str, &str)]| {
        isolated(&dir).environment(variables.iter().copied().chain([("SUFFIX", "0")]))
    };

    let labels = |config: Config| config.load().unwrap().section::<Labels>("s");
    let second = ("KELSON__S__SECOND", "0034");

    // A reference in a variable is replaced, whether it is the whole value or a part of it.
    for (text, expected) in [("${SUFFIX}", "0"), ("80${SUFFIX}", "800")] {
        let section = labels(with_variables(&[("KELSON__S__FIRST", text), second])).unwrap();
        assert_eq!(section.value.first, expected);
        assert_eq!(section.value.second, "0034");
    }

    // An override replaces a variable with a value of its own type.
    let config = with_variables(&[("KELSON__S__FIRST", "0012"), second]);
    let error = labels(config.override_value("s.second", 34)).unwrap_err();
    assert_eq!(
        (error.origin.as_str(), error.key.as_str()),
        ("overrides", "s.second")
    );
    assert_eq!(error.reason, "wrong type");

    // A table that a variable made takes no text of its own.
    let error = labels(with_variables(&[("KELSON__S__FIRST__PART", "1"), second])).unwrap_err();
    assert_eq!(error.key, "s.first");
    assert_eq!(error.reason, "wrong type");
}

#[test]
fn environment_names_accept_digits() {
    let dir = TempDir::new().unwrap();
    let settings = isolated(&dir)
        .environment([("KELSON__S3__MAX_ORDERS", "7")])
        .load()
        .unwrap();
    assert_eq!(settings.section::<Shop>("s3").unwrap().value.max_orders, 7);
}

#[test]
fn each_builder_keeps_its_own_environment_and_quoted_text() {
    // A builder can move to another thread before it loads.
    fn assert_send<T: Send>() {}
    assert_send::<Config>();

    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("kelson.toml"), "shop.label = '${NAME}'").unwrap();
    let first = isolated(&dir).environment([("NAME", "west"), (MAX_ORDERS_VARIABLE, "5")]);
    let second = isolated(&dir).environment([
        ("KELSON__SHOP__LABEL", r#""123""#),
        (MAX_ORDERS_VARIABLE, "6"),
    ]);

    for (config, label, max_orders) in [(second, "123", 6), (first, "west", 5)] {
        let settings = config.load().unwrap();
        let shop = settings.section::<Shop>("shop").unwrap().value;
        assert_eq!(shop.label.as_deref(), Some(label));
        assert_eq!(shop.max_orders, max_orders);
    }
}

#[cfg(any(unix, windows))]
#[test]
fn injected_environment_rejects_non_utf8_values() {
    let dir = TempDir::new().unwrap();
    let mut value = OsString::from(MARKER);
    #[cfg(unix)]
    value.push(OsString::from_vec(vec![0xff]));
    #[cfg(windows)]
    value.push(OsString::from_wide(&[0xd800]));
    assert!(value.to_str().is_none());

    let error = isolated(&dir)
        .environment([("KELSON_PROFILE", value.clone())])
        .load()
        .unwrap_err();
    assert_eq!(error.origin, "KELSON_PROFILE");
    assert_eq!(error.key, "profile");
    assert_eq!(error.reason, "expected UTF-8");
    assert!(error.collection.is_none());
    assert_redacted(&error);

    let error = isolated(&dir)
        .environment([(MAX_ORDERS_VARIABLE, value.clone())])
        .load()
        .unwrap_err();
    assert_eq!(error.origin, MAX_ORDERS_VARIABLE);
    assert_eq!(error.key, "shop.max_orders");
    assert_eq!(error.reason, "expected UTF-8");
    assert!(error.collection.is_none());
    assert_redacted(&error);

    let error = isolated(&dir)
        .default_value("shop.label", "${NAME}")
        .environment([("NAME", value)])
        .load()
        .unwrap_err();
    assert_eq!(error.origin, "defaults");
    assert_eq!(error.key, "shop.label");
    assert_eq!(error.reason, "expected UTF-8 environment variable");
    assert!(error.collection.is_none());
    assert_redacted(&error);
}
