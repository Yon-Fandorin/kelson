//! Checks how SecretString handles plain text and input from other formats.

use kelson_config::SecretString;

use crate::{fixtures::Credentials, support::MARKER};

#[test]
fn owned_and_borrowed_secrets_keep_the_exact_text_and_hide_it_in_debug() {
    let text = format!(" {MARKER} ");
    for secret in [
        SecretString::try_from(text.clone()),
        SecretString::try_from(text.as_str()),
    ] {
        let secret = secret.unwrap();
        assert_eq!(secret.expose_secret(), text);
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
    }
}

#[test]
fn an_empty_secret_error_contains_no_input() {
    for error in [
        SecretString::try_from(String::new()).unwrap_err(),
        SecretString::try_from("").unwrap_err(),
    ] {
        assert_eq!(error.to_string(), "empty secret");
        assert_eq!(format!("{error:?}"), "EmptySecret");
    }
}

// JSON and YAML decode a plain string into a `SecretString`.
#[test]
fn another_format_reads_a_secret_string_as_its_value() {
    let json: Credentials = serde_json::from_str(r#"{"password":"example"}"#).unwrap();
    let yaml: Credentials = serde_saphyr::from_str("password: example").unwrap();
    for credentials in [json, yaml] {
        assert_eq!(credentials.password.expose_secret(), "example");
    }
}

#[test]
fn another_format_reports_a_missing_secret_field() {
    let error = serde_json::from_str::<Credentials>("{}").unwrap_err();
    assert!(
        error.to_string().starts_with("missing field `password`"),
        "{error}"
    );
}
