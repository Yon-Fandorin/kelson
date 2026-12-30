use kelson_config::{Config, serde::Deserialize, validator::Validate};
use serde_json::json;

use super::fixtures::{error_of, load, section_of};
use crate::fixtures::{Shop, Untyped};

#[test]
fn yaml_documents_that_hold_nothing_give_no_settings() {
    for text in [
        "",
        "# Nothing yet.\n",
        "~\n",
        "null\n",
        "---\n",
        "---\n---\n",
    ] {
        let settings = load(text).unwrap();
        assert!(settings.unknown_sections(&[]).is_empty(), "{text:?}");
    }

    for text in [
        "---\ns: 1\n",
        "s: 1\n---\n",
        "s: 1\n...\n",
        "---\n---\ns: 1\n",
        "null\n---\ns: 1\n---\nnull\n",
    ] {
        let settings = load(text).unwrap();
        assert_eq!(settings.unknown_sections(&[]).len(), 1, "{text:?}");
    }
}

#[test]
fn one_yaml_mapping_holds_the_settings() {
    for (text, line, reason) in [
        ("a: 1\n---\nb: 2\n", 3, "expected one YAML document"),
        ("\n- a\n", 2, "expected a YAML mapping"),
        ("abc\n", 1, "expected a YAML mapping"),
    ] {
        let error = error_of(text);
        assert_eq!(error.reason, reason, "{text}");
        assert_eq!(error.line, Some(line), "{text}");
    }
}

#[test]
fn yaml_gives_the_values_that_toml_gives() {
    let yaml = "\
s:
  text: hello
  quoted: '12'
  whole: -3
  fraction: 1.5
  flag: true
  list: [1, two]
  table:
    deeper:
      - name: a
  reference: ${ORDERS_HOST}
";
    let toml = "\
[s]
text = 'hello'
quoted = '12'
whole = -3
fraction = 1.5
flag = true
list = [1, 'two']
table = { deeper = [{ name = 'a' }] }
reference = '${ORDERS_HOST}'
";
    let values_of = |path: &str, text: &str| {
        let config = Config::new()
            .environment([("ORDERS_HOST", "db"), ("KELSON__S__WHOLE", "4")])
            .file_text(path, text);
        let settings = config.load().unwrap();

        settings.section::<Untyped>("s").unwrap().value.value
    };

    let expected = json!({
        "text": "hello",
        "quoted": "12",
        "whole": 4,
        "fraction": 1.5,
        "flag": true,
        "list": [1, "two"],
        "table": { "deeper": [{ "name": "a" }] },
        "reference": "db",
    });
    assert_eq!(values_of("app.yaml", yaml), expected);
    assert_eq!(values_of("app.toml", toml), expected);
}

#[test]
fn plain_scalars_follow_yaml_1_2() {
    let text = "\
s:
  no: [no, on, yes, y, off]
  flags: [true, False, TRUE]
  padded: [0755, -007]
  numbers: [1_000, 0x1F, 0X1F, 0o17]
  other: ['22:22', 22:22]
";
    assert_eq!(
        section_of(text),
        json!({
            "no": ["no", "on", "yes", "y", "off"],
            "flags": [true, false, true],
            "padded": ["0755", "-007"],
            "numbers": [1000, 31, 31, 15],
            "other": ["22:22", "22:22"],
        })
    );
}

#[test]
fn only_the_tags_of_the_yaml_types_are_read() {
    let text = "s: [!!str 1, !!int '5', !!binary aGVsbG8=]\n";
    assert_eq!(section_of(text), json!(["1", 5, "hello"]));

    for tag in [
        "!vault x",
        "!env {a: b}",
        "!!set {x, y}",
        "!!omap [{a: 1}]",
        "!!timestamp 2001-01-01",
    ] {
        let error = error_of(&format!("a: 1\nshop: {tag}\n"));
        assert_eq!(error.reason, "unsupported YAML tag", "{tag}");
        assert_eq!(error.line, Some(2), "{tag}");
    }
}

#[test]
fn any_number_of_comment_lines_are_read() {
    // The tests turn on the parser's `comments` feature, which limits comment lines in a row.
    let text = format!("s:\n{}  a: 1\n", "  # note\n".repeat(1_025));
    assert_eq!(section_of(&text), json!({ "a": 1 }));
}

#[test]
fn yaml_infinity_is_written_and_never_an_overflow() {
    #[derive(Deserialize, Validate)]
    struct Limits {
        high: f64,
        low: f64,
        unset: f64,
    }

    // The text before the numbers takes more bytes than characters.
    let text = "이름: 가게\ns:\n  high: .inf\n  low: -.Inf\n  unset: .nan\n";
    let settings = load(text).unwrap();
    let limits = settings.section::<Limits>("s").unwrap().value;
    assert_eq!(limits.high, f64::INFINITY);
    assert_eq!(limits.low, f64::NEG_INFINITY);
    assert!(limits.unset.is_nan());

    // Only what the number itself writes counts, not an `inf` before it.
    for number in ["1e999", "-1e999", "!!float '1e999'"] {
        let error = error_of(&format!("이름: infra\ns:\n  high: {number}\n"));
        assert_eq!(error.reason, "YAML number out of range", "{number}");
        assert_eq!(error.key, "s.high", "{number}");
        assert_eq!(error.line, Some(3), "{number}");
    }
}

#[test]
fn an_ignored_yaml_field_accepts_infinity_but_rejects_overflow() {
    let settings = load("shop:\n  max_orders: 1\n  extra: .inf\n").unwrap();
    let shop = settings.section::<Shop>("shop").unwrap();
    assert_eq!(shop.warnings.len(), 1);
    assert_eq!(
        shop.warnings[0].to_string(),
        "app.yaml:3 (shop.extra): unknown key"
    );

    let error = load("shop:\n  max_orders: 1\n  extra: 1e999\n").unwrap_err();
    assert_eq!(
        error.to_string(),
        "app.yaml:3 (shop.extra): YAML number out of range"
    );
}

#[test]
fn yaml_integers_reach_as_far_as_those_of_builder_inputs() {
    let text = format!("s: [{}, {}]\n", i64::MIN, u64::MAX);
    assert_eq!(section_of(&text), json!([i64::MIN, u64::MAX]));

    for number in ["18446744073709551616", "-9223372036854775809"] {
        let error = error_of(&format!("s:\n  n: {number}\n"));
        assert_eq!(error.reason, "integer out of range", "{number}");
        assert_eq!(error.key, "s.n", "{number}");
        assert_eq!(error.line, Some(2), "{number}");
    }
}

#[test]
fn anchors_aliases_and_merge_keys_are_read() {
    let text = "\
defaults: &defaults
  name: ok
  port: 1
s:
  copy: *defaults
  own:
    <<: *defaults
    port: 2
  first:
    <<: [{port: 3}, *defaults]
  twice:
    !!merge <<: *defaults
    <<: {port: 4, name: later}
";
    assert_eq!(
        section_of(text),
        json!({
            "copy": { "name": "ok", "port": 1 },
            "own": { "name": "ok", "port": 2 },
            "first": { "name": "ok", "port": 3 },
            "twice": { "name": "ok", "port": 1 },
        })
    );
}

#[test]
fn a_yaml_key_is_given_once() {
    let error = error_of("a: 1\na: 2\n");
    assert_eq!(error.reason, "duplicate key");
    assert_eq!(error.line, Some(2));

    // The parser takes these for two keys, as a number and a string.
    let error = error_of("s:\n  1: a\n  '1': b\n");
    assert_eq!(error.reason, "duplicate key");
    assert_eq!(error.key, "s.1");
    assert_eq!(error.line, Some(3));

    // A number as a key is the key that it spells.
    assert_eq!(section_of("s: {8: a}\n"), json!({ "8": "a" }));
}
