//! Checks the public secret type with each feature independently.

use kelson_secret::{EmptySecret, SecretString};
#[cfg(feature = "serde")]
use serde::{
    Deserialize,
    de::value::{
        BytesDeserializer, CharDeserializer, Error as ValueError, I128Deserializer,
        U128Deserializer,
    },
};

#[test]
fn a_clone_keeps_the_exact_text_and_redacts_debug_output() {
    let original = SecretString::try_from(" 0012 ").unwrap();
    let copy = original.clone();
    drop(original);

    assert_eq!(copy.expose_secret(), " 0012 ");
    assert_eq!(format!("{copy:?}"), "[REDACTED]");
}

#[test]
fn parsing_preserves_whitespace_and_rejects_empty_text() {
    let secret = " 0012 ".parse::<SecretString>().unwrap();
    assert_eq!(secret.expose_secret(), " 0012 ");
    assert_eq!("".parse::<SecretString>().unwrap_err(), EmptySecret);
}

#[test]
fn empty_text_returns_empty_secret() {
    assert_eq!(SecretString::try_from("").unwrap_err(), EmptySecret);
    assert_eq!(
        SecretString::try_from(String::new()).unwrap_err(),
        EmptySecret
    );
    assert_eq!(EmptySecret.to_string(), "empty secret");
}

#[cfg(feature = "serde")]
#[test]
fn json_accepts_nonempty_strings_and_rejects_empty_ones() {
    let secret: SecretString = serde_json::from_str(r#""0012""#).unwrap();
    assert_eq!(secret.expose_secret(), "0012");
    assert!(serde_json::from_str::<SecretString>(r#""""#).is_err());
}

// Asked for a string, `serde_json` would write these errors itself and quote the value in them.
#[cfg(feature = "serde")]
#[test]
fn json_errors_omit_non_string_values() {
    let scalar = "a value that is not a string";
    for (input, found) in [
        ("123456", scalar),
        ("-123456", scalar),
        // `serde_json` reads an integer this large as a float.
        ("340282366920938463463374607431768211455", scalar),
        ("1234.5", scalar),
        ("true", scalar),
        ("false", scalar),
        ("null", "null"),
        (r#"["123456"]"#, "sequence"),
        (r#"{"key":"123456"}"#, "map"),
    ] {
        let value: serde_json::Value = serde_json::from_str(input).unwrap();
        let expected = format!("invalid type: {found}, expected a string");
        for error in [
            serde_json::from_str::<SecretString>(input).unwrap_err(),
            serde_json::from_value::<SecretString>(value).unwrap_err(),
        ] {
            // Only a position can follow the fixed text.
            let message = error.to_string();
            assert!(message.starts_with(&expected), "{input}: {message}");
            assert!(!format!("{message} {error:?}").contains("123456"));
        }
    }
}

// `serde_json` does not produce these. The `Visitor` defaults would read the character as a
// string and keep the other values in their error.
#[cfg(feature = "serde")]
#[test]
fn characters_bytes_and_wide_integers_are_rejected() {
    for result in [
        SecretString::deserialize(CharDeserializer::<ValueError>::new('7')),
        SecretString::deserialize(BytesDeserializer::<ValueError>::new(b"123456")),
        SecretString::deserialize(I128Deserializer::<ValueError>::new(-123_456)),
        SecretString::deserialize(U128Deserializer::<ValueError>::new(123_456)),
    ] {
        assert_eq!(
            result.unwrap_err().to_string(),
            "invalid type: a value that is not a string, expected a string"
        );
    }
}

#[cfg(feature = "schemars")]
#[test]
fn the_schema_describes_a_string() {
    let schema = schemars::schema_for!(SecretString);
    assert_eq!(schema.as_value()["type"], "string");
}
