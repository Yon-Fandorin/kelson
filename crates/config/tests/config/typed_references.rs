//! Number and boolean fields that take the text of one `${ }` reference.

use std::{collections::BTreeMap, fmt::Debug, fs, num::NonZeroU16, time::Duration};

use kelson_config::{
    Config, Diagnostic, SecretString, deserialize_duration,
    serde::{Deserialize, de::DeserializeOwned},
    validator::{Validate, ValidationErrors},
};
use tempfile::TempDir;

use crate::support::{MARKER, assert_redacted, isolated};

// Loads the reference `${X}` as `section.value` with `X` set to `text`, and decodes it as `T`.
fn decode<T: DeserializeOwned>(text: &str) -> Result<T, Diagnostic> {
    let settings = Config::new()
        .without_files()
        .environment([("X", text)])
        .override_value("section.value", "${X}")
        .load()?;

    let section = settings.section::<Unchecked<T>>("section")?;

    Ok(section.value.value)
}

#[derive(Deserialize)]
struct Unchecked<T> {
    value: T,
}

impl<T> Validate for Unchecked<T> {
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

#[expect(clippy::panic, reason = "a helper that only the tests call")]
#[track_caller]
fn assert_fails<T: DeserializeOwned + Debug>(text: &str, reason: &str) {
    let error = match decode::<T>(text) {
        Ok(value) => panic!("{text:?} decoded as {value:?}"),
        Err(error) => error,
    };

    assert_eq!(error.origin, "overrides", "{text}");
    assert_eq!(error.key, "section.value", "{text}");
    assert_eq!(error.reason, reason, "{text}");
    assert_redacted(&error);
}

#[test]
fn the_field_type_decides_how_a_reference_reads() {
    assert_eq!(decode::<u8>("255").unwrap(), 255);
    assert_eq!(decode::<u16>("0012").unwrap(), 12);
    assert_eq!(decode::<u32>("+5").unwrap(), 5);
    assert_eq!(decode::<u64>("18446744073709551615").unwrap(), u64::MAX);
    assert_eq!(decode::<usize>("7").unwrap(), 7);
    assert_eq!(decode::<i8>("-128").unwrap(), -128);
    assert_eq!(decode::<i16>("-2").unwrap(), -2);
    assert_eq!(decode::<i32>("-3").unwrap(), -3);
    assert_eq!(decode::<i64>("-9223372036854775808").unwrap(), i64::MIN);
    assert_eq!(decode::<i128>("-4").unwrap(), -4);
    assert_eq!(decode::<u128>("4").unwrap(), 4);
    assert_eq!(decode::<NonZeroU16>("9").unwrap().get(), 9);
    assert_eq!(decode::<f32>("0.5").unwrap(), 0.5);
    assert_eq!(decode::<f64>("5").unwrap(), 5.0);
    assert_eq!(decode::<f64>("-1.5e3").unwrap(), -1500.0);
    assert!(decode::<f64>("inf").unwrap().is_infinite());
    assert!(decode::<f64>("nan").unwrap().is_nan());
    assert!(decode::<bool>("true").unwrap());
    assert!(!decode::<bool>("false").unwrap());

    // A string field keeps text that looks like something else.
    for text in ["0012", "true", "1.50", "-0"] {
        assert_eq!(decode::<String>(text).unwrap(), text);
    }
}

#[test]
fn a_reference_that_does_not_fit_the_field_fails_without_showing_it() {
    for text in [MARKER, "", " 8080", "8080 ", "1.5", "0x10", "1_000", "true"] {
        assert_fails::<u16>(text, "wrong type");
    }

    for text in ["1", "TRUE", "yes", MARKER] {
        assert_fails::<bool>(text, "wrong type");
    }

    for text in [MARKER, "1e999", "-1e999", "1.0.0"] {
        assert_fails::<f64>(text, "wrong type");
    }

    assert_fails::<u16>("65536", "invalid value");
    assert_fails::<u16>("-1", "invalid value");
    assert_fails::<NonZeroU16>("0", "invalid value");
    // Larger integers than a setting can hold stay out of every field.
    assert_fails::<u128>("18446744073709551616", "invalid value");
    assert_fails::<i128>("-9223372036854775809", "invalid value");
}

#[test]
fn validation_runs_on_the_converted_value() {
    #[derive(Debug, Deserialize, Validate)]
    struct Limits {
        #[validate(range(min = 1, max = 10))]
        count: u128,
    }

    let load = |text: &str| {
        Config::new()
            .without_files()
            .environment([("COUNT", text)])
            .override_value("limits.count", "${COUNT}")
            .load()
            .unwrap()
            .section::<Limits>("limits")
    };

    assert_eq!(load("10").unwrap().value.count, 10);
    assert_eq!(load("11").unwrap_err().reason, "outside the allowed range");
    assert_eq!(
        load("18446744073709551615").unwrap_err().reason,
        "outside the allowed range"
    );
}

#[test]
fn options_containers_and_variants_convert_each_reference() {
    #[derive(Debug, Deserialize)]
    struct Port(u16);

    #[derive(Debug, Deserialize)]
    enum Mode {
        Fixed(u16),
        Range { low: u16, high: u16 },
        Pair(u16, bool),
    }

    #[derive(Debug, Deserialize, Validate)]
    struct Values {
        some: Option<u16>,
        list: Vec<u16>,
        pair: (u16, bool),
        map: BTreeMap<String, f64>,
        port: Port,
        fixed: Mode,
        range: Mode,
        tuple: Mode,
        #[serde(deserialize_with = "deserialize_duration")]
        timeout: Duration,
        defaulted: u16,
        nested: u16,
        from_file: u16,
        from_env: bool,
    }

    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("port"), "7000\n").unwrap();
    fs::write(
        dir.path().join("kelson.toml"),
        r#"
        [values]
        some = "${N}"
        list = ["${N}", 2, "${UNSET:-3}"]
        pair = ["${N}", "${FLAG}"]
        map = { half = "${HALF}" }
        port = "${N}"
        fixed.Fixed = "${N}"
        range.Range = { low = "${N}", high = "${N}" }
        tuple.Pair = ["${N}", "${FLAG}"]
        timeout = "${TIMEOUT:-30s}"
        defaulted = "${UNSET:-8080}"
        nested = "${UNSET:-${ALSO_UNSET:-80}}"
        from_file = "${file:port}"
    "#,
    )
    .unwrap();

    let values = isolated(&dir)
        .environment([
            ("N", "1"),
            ("FLAG", "true"),
            ("HALF", "0.5"),
            ("KELSON__VALUES__FROM_ENV", "${FLAG}"),
        ])
        .load()
        .unwrap()
        .section::<Values>("values")
        .unwrap()
        .value;

    assert_eq!(values.some, Some(1));
    assert_eq!(values.list, [1, 2, 3]);
    assert_eq!(values.pair, (1, true));
    assert_eq!(values.map["half"], 0.5);
    assert_eq!(values.port.0, 1);
    assert!(matches!(values.fixed, Mode::Fixed(1)));
    assert!(matches!(values.range, Mode::Range { low: 1, high: 1 }));
    assert!(matches!(values.tuple, Mode::Pair(1, true)));
    assert_eq!(values.timeout, Duration::from_secs(30));
    assert_eq!(values.defaulted, 8080);
    assert_eq!(values.nested, 80);
    assert_eq!(values.from_file, 7000);
    assert!(values.from_env);
}

#[test]
fn a_reference_converts_only_at_its_own_key() {
    #[derive(Debug, Deserialize)]
    struct Db<P> {
        port: P,
    }

    #[derive(Debug, Deserialize)]
    struct Ports<P> {
        #[serde(rename = "db.port")]
        dotted: u16,
        db: Db<P>,
        #[serde(alias = "old_port")]
        port: u16,
        grid: Vec<Vec<u16>>,
    }

    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("kelson.toml"),
        r#"
        [section.value]
        "db.port" = "${N}"
        db.port = "8080"
        old_port = "${N}"
        grid = [["${N}"]]
    "#,
    )
    .unwrap();

    let settings = isolated(&dir).environment([("N", "1")]).load().unwrap();

    let section = settings.section::<Unchecked<Ports<String>>>("section");
    let ports = section.unwrap().value.value;
    assert_eq!((ports.dotted, ports.port), (1, 1));
    assert_eq!(ports.db.port, "8080");
    assert_eq!(ports.grid, [[1]]);

    // The plain key `db.port` was not written as a reference, unlike the key that holds a dot.
    let error = settings
        .section::<Unchecked<Ports<u16>>>("section")
        .err()
        .unwrap();
    assert_eq!(error.key, "section.value.db.port");
    assert_eq!(error.reason, "wrong type");
}

#[test]
fn an_empty_replacement_still_sets_the_field() {
    assert_fails::<Option<u16>>("", "wrong type");
    assert_fails::<Option<SecretString>>("", "empty secret");
    assert_eq!(decode::<Option<String>>("").unwrap(), Some(String::new()));
}

#[test]
fn only_a_string_that_is_one_reference_converts() {
    for text in [
        "8080", "80${X}", "${X}0", " ${X}", "${X}${X}", "$$${X}", "$${X}",
    ] {
        let settings = Config::new()
            .without_files()
            .environment([("X", "80")])
            .override_value("section.value", text)
            .load()
            .unwrap();
        let error = settings.section::<Unchecked<u16>>("section").err().unwrap();
        assert_eq!(error.reason, "wrong type", "{text}");
    }
}

// Serde buffers these inputs before it knows the field's type, so the text stays a string.
#[test]
fn buffered_inputs_keep_a_reference_as_a_string() {
    #[derive(Debug, Deserialize)]
    struct Inner {
        #[serde(rename = "value")]
        _value: u16,
    }

    #[derive(Debug, Deserialize)]
    struct Flat {
        #[serde(flatten)]
        _inner: Inner,
    }

    #[derive(Debug, Deserialize)]
    #[serde(untagged)]
    enum Untagged {
        Number(#[expect(dead_code, reason = "only the variant matters")] u16),
        Text(#[expect(dead_code, reason = "only the variant matters")] String),
    }

    #[derive(Debug, Deserialize)]
    #[serde(tag = "kind")]
    enum Internal {
        Fixed {
            #[serde(rename = "value")]
            _value: u16,
        },
    }

    #[derive(Debug, Deserialize)]
    #[serde(tag = "kind", content = "data")]
    enum Adjacent {
        Fixed(#[expect(dead_code, reason = "only the failure matters")] u16),
    }

    #[derive(Debug, Deserialize)]
    struct Outer {
        #[serde(rename = "value")]
        _value: u16,
        #[serde(flatten)]
        _rest: BTreeMap<String, String>,
    }

    fn load<T: DeserializeOwned>(entries: &[(&str, &str)]) -> Result<T, Diagnostic> {
        let config = entries.iter().fold(
            Config::new().without_files().environment([("N", "1")]),
            |config, (key, value)| config.override_value(key, value),
        );

        Ok(config
            .load()?
            .section::<Unchecked<T>>("section")?
            .value
            .value)
    }

    let reference = ("section.value.value", "${N}");
    assert_eq!(load::<Flat>(&[reference]).unwrap_err().reason, "wrong type");
    assert_eq!(
        load::<Internal>(&[reference, ("section.value.kind", "Fixed")])
            .unwrap_err()
            .reason,
        "wrong type"
    );
    let adjacent = [
        ("section.value.kind", "Fixed"),
        ("section.value.data", "${N}"),
    ];
    assert_eq!(
        load::<Adjacent>(&adjacent).unwrap_err().reason,
        "wrong type"
    );

    // Serde reads the tag first here, because `kind` comes before `value`, and then knows the
    // type of the content.
    #[derive(Debug, Deserialize)]
    #[serde(tag = "kind", content = "value")]
    enum TagFirst {
        Fixed(u16),
    }

    assert!(matches!(
        load::<TagFirst>(&[reference, ("section.value.kind", "Fixed")]).unwrap(),
        TagFirst::Fixed(1)
    ));

    assert!(matches!(
        load::<Untagged>(&[("section.value", "${N}")]).unwrap(),
        Untagged::Text(_)
    ));

    // A field beside a flattened one is still read with its type.
    load::<Outer>(&[reference]).unwrap();
}
