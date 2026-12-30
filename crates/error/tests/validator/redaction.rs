//! Checks that logs and error records omit rejected values.

use std::{error::Error as StdError, io, sync::Arc};

use kelson_error::{Error, Kind, builtin};
use serde_json::json;
use validator::Validate;

use super::fixture::invalid_signup;

fn assert_inputs_hidden(error: &Error) {
    for text in [
        error.to_string(),
        format!("{error:#}"),
        format!("{error:?}"),
        format!("{error:#?}"),
        json!(error.to_record()).to_string(),
    ] {
        for input in ["original", "first", "second"] {
            assert!(!text.contains(input), "{text}");
        }
    }
}

#[test]
fn boxed_and_shared_validation_errors_keep_violations_and_omit_inputs() {
    let errors = invalid_signup().validate().unwrap_err();
    for error in [
        Error::from(Box::new(errors.clone())),
        Error::from(Arc::new(errors)),
    ] {
        assert_eq!(error.kind(), Kind::InvalidArgument);
        assert_eq!(error.code(), builtin::VALIDATION_FAILED);
        assert_eq!(error.violations().unwrap().len(), 2);
        assert_inputs_hidden(&error);
    }
}

fn mismatch() -> validator::ValidationError {
    let mut rule = validator::ValidationError::new("mismatch");
    rule.add_param("value".into(), &"first");
    rule.add_param("other".into(), &"original");

    rule
}

#[test]
fn a_single_rule_keeps_its_source_and_logs_only_the_rule_name() {
    let error = Error::from(mismatch());
    assert!(error.is::<validator::ValidationError>());
    let shared: Arc<dyn StdError + Send + Sync> = Arc::new(mismatch());
    for (wrapper, error) in [
        ("unwrapped", error),
        ("box", Error::from(Box::new(mismatch()))),
        ("arc", Error::from(Arc::new(mismatch()))),
        ("shared source", Error::from(shared)),
        ("io", Error::from(io::Error::other(mismatch()))),
        #[cfg(feature = "sqlx")]
        (
            "sqlx",
            Error::from(sqlx::Error::Decode(Box::new(mismatch()))),
        ),
    ] {
        assert_eq!(error.kind(), Kind::Internal, "{wrapper}");
        assert_eq!(
            error.to_string(),
            "validation failed: validation.mismatch",
            "{wrapper}"
        );
        assert_inputs_hidden(&error);
    }
}

#[cfg(feature = "derive")]
#[test]
fn wrapped_validation_errors_hide_inputs_in_logs_and_records() {
    #[derive(Debug, Error)]
    enum SignupError {
        #[error(InvalidArgument, "invalid signup")]
        Invalid(#[from] validator::ValidationErrors),
        #[error(InvalidArgument, "invalid signup")]
        Shared(#[from] Arc<validator::ValidationErrors>),
        #[error(InvalidArgument, "mismatched passwords")]
        Mismatch(#[from] validator::ValidationError),
    }

    let errors = invalid_signup().validate().unwrap_err();
    let error = Error::from(SignupError::from(errors.clone())).context("creating account");
    assert_eq!(error.code(), SignupError::INVALID);
    assert!(
        error
            .source_chain()
            .any(|cause| cause.is::<validator::ValidationErrors>())
    );
    let record = error.to_record();
    assert_eq!(record.causes[0], "invalid signup");
    assert!(
        record.causes[1].contains("/confirmation (validation.must_match)"),
        "{record:?}"
    );
    assert_inputs_hidden(&error);

    let error = Error::from(SignupError::from(Arc::new(errors)));
    assert_eq!(error.code(), SignupError::SHARED);
    assert_eq!(error.to_record().causes, record.causes);
    assert_inputs_hidden(&error);

    let error = Error::from(SignupError::from(mismatch()));
    assert_eq!(error.code(), SignupError::MISMATCH);
    assert!(format!("{error:#}").contains("validation.mismatch"));
    assert_inputs_hidden(&error);
}
