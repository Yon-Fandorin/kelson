//! Verifies duration and byte-size inputs, including their schema.

use std::{fs, time::Duration};

#[cfg(feature = "schema")]
use kelson_config::{Config, schemars::JsonSchema};
use kelson_config::{serde::Deserialize, validator::Validate};
use tempfile::TempDir;

use crate::support::{MARKER, assert_redacted, isolated};

const BAD_DURATION: &str = "invalid duration; expected digits followed by ns, us, ms, s, m, h or d";

const BAD_SIZE: &str = "invalid byte size; expected digits followed by B, KiB, MiB, GiB or TiB";

#[derive(Deserialize, Validate)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(crate = "kelson_config::schemars"))]
struct Budgets {
    #[serde(deserialize_with = "kelson_config::deserialize_duration")]
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    timeout: Duration,
    #[serde(deserialize_with = "kelson_config::deserialize_byte_size")]
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    payload: u64,
}

#[test]
fn units_apply_only_to_selected_fields_after_merging_and_substitution() {
    #[derive(Deserialize, Validate)]
    struct Text {
        timeout: String,
        payload: String,
    }

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    fs::write(&path, "api.timeout = '${WAIT}s'\napi.payload = 'bad'").unwrap();
    let variable = "KELSON__API__PAYLOAD";
    let config = isolated(&dir).environment([("WAIT", "30"), (variable, MARKER)]);
    let settings = config.load().unwrap();
    let error = settings.section::<Budgets>("api").unwrap_err();
    assert_eq!(error.origin, variable);
    assert_eq!(error.key, "api.payload");
    assert_eq!(error.reason, BAD_SIZE);
    assert_redacted(&error);

    let text = settings.section::<Text>("api").unwrap().value;
    assert_eq!(text.timeout, "30s");
    assert_eq!(text.payload, MARKER);

    let corrected = config.override_value("api.payload", "2MiB").load().unwrap();
    let api = corrected.section::<Budgets>("api").unwrap();
    assert_eq!(api.value.timeout, Duration::from_secs(30));
    assert_eq!(api.value.payload, 2_097_152);
    assert!(api.warnings.is_empty());
}

#[test]
fn durations_accept_whole_units_through_the_full_duration_range() {
    let dir = TempDir::new().unwrap();
    for (text, expected) in [
        ("0s", Duration::ZERO),
        ("01ns", Duration::from_nanos(1)),
        ("17us", Duration::from_micros(17)),
        ("1500ms", Duration::from_millis(1500)),
        ("2m", Duration::from_secs(120)),
        ("3h", Duration::from_secs(10_800)),
        ("1d", Duration::from_secs(86_400)),
        ("18446744073709551615s", Duration::from_secs(u64::MAX)),
        ("18446744073709551615999999999ns", Duration::MAX),
    ] {
        let settings = isolated(&dir)
            .default_value("api.timeout", text)
            .default_value("api.payload", "0B")
            .load()
            .unwrap();
        let api = settings.section::<Budgets>("api").unwrap();
        assert_eq!(api.value.timeout, expected, "{text}");
    }
}

#[test]
fn sizes_use_binary_multipliers_and_accept_the_full_byte_range() {
    let dir = TempDir::new().unwrap();
    for (text, expected) in [
        ("0B", 0),
        ("2KiB", 2048),
        ("3MiB", 3_145_728),
        ("1GiB", 1_073_741_824),
        ("1TiB", 1_099_511_627_776),
        ("18446744073709551615B", u64::MAX),
    ] {
        let settings = isolated(&dir)
            .default_value("api.timeout", "1s")
            .default_value("api.payload", text)
            .load()
            .unwrap();
        let api = settings.section::<Budgets>("api").unwrap();
        assert_eq!(api.value.payload, expected, "{text}");
    }
}

#[test]
fn unit_errors_distinguish_syntax_from_overflow_at_the_failing_index() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    let config = isolated(&dir);

    for (timeout, payload, field, reason) in [
        ("''", "'1B'", "timeout", BAD_DURATION),
        ("'1'", "'1B'", "timeout", BAD_DURATION),
        ("'1s'", "'1'", "payload", BAD_SIZE),
        ("'1s'", "'1B '", "payload", BAD_SIZE),
        ("'1S'", "'1B'", "timeout", BAD_DURATION),
        ("'1s'", "'1MB'", "payload", BAD_SIZE),
        (
            "'18446744073709551616000000000ns'",
            "'1B'",
            "timeout",
            "duration out of range",
        ),
        (
            "'340282366920938463463374607431768211455d'",
            "'1B'",
            "timeout",
            "duration out of range",
        ),
        (
            "'1s'",
            "'18446744073709551616B'",
            "payload",
            "byte size out of range",
        ),
        ("'1s'", "'16777216TiB'", "payload", "byte size out of range"),
        ("1", "'1B'", "timeout", "wrong type"),
        ("'1s'", "true", "payload", "wrong type"),
    ] {
        let input = format!(
            "api = [{{ timeout = '1s', payload = '1B' }}, {{ timeout = {timeout}, payload = {payload} }}]"
        );
        fs::write(&path, input).unwrap();
        let settings = config.load().unwrap();
        let error = settings.section::<Vec<Budgets>>("api").unwrap_err();
        assert_eq!(error.origin, path.display().to_string());
        assert_eq!(error.key, format!("api.1.{field}"));
        assert_eq!(error.reason, reason, "{timeout} {payload}");
    }
}

#[test]
fn units_require_ascii_digits_followed_by_one_matching_suffix() {
    let dir = TempDir::new().unwrap();
    for (key, reason, suffix) in [
        ("api.timeout", BAD_DURATION, "s"),
        ("api.payload", BAD_SIZE, "B"),
    ] {
        for number in ["", " ", " 1", "1 ", "-1", "+1", "1.2", "1_0", "２", "1s2"] {
            let settings = isolated(&dir)
                .default_value("api.timeout", "1s")
                .default_value("api.payload", "1B")
                .override_value(key, format!("{number}{suffix}"))
                .load()
                .unwrap();
            let error = settings.section::<Budgets>("api").unwrap_err();
            assert_eq!(error.key, key);
            assert_eq!(error.reason, reason, "{number}{suffix}");
        }
    }
}

#[cfg(feature = "schema")]
#[test]
fn schema_describes_the_input_keys_and_string_units_in_a_nested_section() {
    #[derive(JsonSchema)]
    #[schemars(crate = "kelson_config::schemars")]
    struct Document {
        #[serde(rename(deserialize = "api", serialize = "output"))]
        _budgets: Budgets,
    }

    let schema = Config::new().schema::<Document>().to_value();
    assert_eq!(schema["$schema"], "http://json-schema.org/draft-07/schema#");
    assert_eq!(schema["required"][0], "api");

    let reference = schema["properties"]["api"]["$ref"].as_str().unwrap();
    let section = schema
        .pointer(reference.strip_prefix('#').unwrap())
        .unwrap();
    assert_eq!(section["properties"]["timeout"]["type"], "string");
    assert_eq!(section["properties"]["payload"]["type"], "string");
}
