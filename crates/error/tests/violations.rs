//! Collecting field violations.

use kelson_error::{Error, Kind, Violation, Violations, builtin};
use serde_json::json;

#[test]
fn push_error_keeps_the_code_message_and_arguments() {
    let error = Error::new(Kind::InvalidArgument, "order.too_many")
        .arg("max", 5)
        .with_public_message("at most 5");
    let mut violations = Violations::new();
    violations.push_error("/qty", error);

    let violation = violations.iter().next().unwrap();
    assert_eq!(violation.pointer, "/qty");
    assert_eq!(violation.code, "order.too_many");
    assert_eq!(violation.detail.as_deref(), Some("at most 5"));
    assert_eq!(violation.args.get("max"), Some(&json!(5)));
}

#[test]
fn an_internal_error_contributes_only_its_code() {
    let error = Error::msg("disk")
        .with_public_message("private")
        .arg("tenant", "private");
    let mut violations = Violations::new();
    violations.push_error("/store", error);

    assert_eq!(
        serde_json::to_value(&violations).unwrap(),
        json!([{"pointer": "/store", "code": "kelson.internal"}])
    );
}

#[test]
fn finish_fails_only_when_there_are_violations() {
    let mut violations = Violations::new();
    violations.check(true, "/qty", || -> Error { panic!("the check passed") });
    assert!(violations.finish().is_ok());
    assert!(Violations::new().finish().is_ok());

    let mut violations = Violations::new();
    violations.push(Violation::new("/id", "order.invalid_id"));
    violations.push(Violation::new("/qty", "order.invalid_qty"));
    let error = violations.finish().unwrap_err();
    assert_eq!(error.code(), builtin::VALIDATION_FAILED);
    assert_eq!(error.arg_value::<usize>("count"), Some(2));
}

#[test]
fn replacing_the_violations_of_a_validation_error_updates_their_count() {
    let mut one = Violations::new();
    one.push(Violation::new("/a", "validation.range"));
    let mut two = one.clone();
    two.push(Violation::new("/b", "validation.range"));

    let error = Error::from(one).with_violations(two);

    assert_eq!(error.arg_value::<usize>("count"), Some(2));
}
