use kelson_config::{
    Config, Diagnostic,
    schemars::{self, JsonSchema},
    serde::{Deserialize, de::DeserializeOwned},
    validator::{Validate, ValidationErrors},
};
use serde_json::{Value, json};

const ENVIRONMENT: [(&str, &str); 8] = [
    ("PORT", "5432"),
    ("NEGATIVE", "-1"),
    ("FLAG", "true"),
    ("RATIO", "0.5"),
    ("MODE", "fast"),
    ("END", "st"),
    ("OFF", "off"),
    ("KIND", "tcp"),
];

#[derive(Deserialize, JsonSchema)]
pub struct Document<T> {
    #[serde(rename = "section")]
    _section: Section<T>,
}

#[derive(Deserialize, JsonSchema)]
struct Section<T> {
    #[serde(rename = "value")]
    _value: T,
}

impl<T> Validate for Section<T> {
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct Port(#[expect(dead_code, reason = "only the decoding matters")] u16);

// Returns whether the schema of a section whose `value` is a `T` accepts `value`.
#[expect(clippy::unwrap_used, reason = "a helper that only the tests call")]
pub fn accepts<T: JsonSchema>(value: &Value) -> bool {
    let schema = Config::new().schema::<Document<T>>().to_value();
    let validator = jsonschema::validator_for(&schema).unwrap();

    validator.is_valid(&json!({ "section": { "value": value } }))
}

pub fn load<T: DeserializeOwned>(value: &Value) -> Result<(), Diagnostic> {
    let settings = Config::new()
        .without_files()
        .environment(ENVIRONMENT)
        .override_value("section.value", value)
        .load()?;
    settings.section::<Section<T>>("section")?;

    Ok(())
}

// The schema and the load both take each value.
#[track_caller]
pub fn assert_taken<T: DeserializeOwned + JsonSchema>(values: &[Value]) {
    for value in values {
        assert!(accepts::<T>(value), "the schema rejects {value}");
        assert!(load::<T>(value).is_ok(), "the load rejects {value}");
    }
}

// The schema and the load both reject each value.
#[track_caller]
pub fn assert_refused<T: DeserializeOwned + JsonSchema>(values: &[Value]) {
    for value in values {
        assert!(!accepts::<T>(value), "the schema accepts {value}");
        assert!(load::<T>(value).is_err(), "the load accepts {value}");
    }
}
