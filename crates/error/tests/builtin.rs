//! kelson's own codes.

use std::collections::HashSet;

use kelson_error::{
    Error, Kind, RenderContext, Renderer,
    builtin::{CODES, PAYLOAD_TOO_LARGE, VALIDATION_FAILED},
    is_valid_code, registered_codes,
};

#[test]
fn codes_are_valid_and_unique() {
    let registered = registered_codes();
    assert_eq!(registered.len(), CODES.len());
    let mut seen = HashSet::new();
    for info in CODES {
        assert!(registered.contains(info));
        assert!(is_valid_code(info.code), "{}", info.code);
        assert!(info.code.starts_with("kelson."));
        assert!(seen.insert(info.code), "duplicate {}", info.code);
    }

    for kind in Kind::ALL.iter().copied() {
        let fallback = CODES
            .iter()
            .find(|info| info.code == kind.default_code().as_str());
        assert_eq!(
            fallback.map(|info| (info.kind, info.status)),
            Some((kind, kind.http_status())),
            "{kind}"
        );
    }
}

#[test]
fn one_off_errors_follow_builtin_statuses_unless_overridden() {
    for info in CODES {
        let error = Error::new(info.kind, info.code);
        assert_eq!(error.status(), info.status, "{}", info.code);
        assert_eq!(error.public_message(), info.public_message, "{}", info.code);
    }

    // The loop reads both sides from one table, so state the two special entries here.
    let upload = Error::new(Kind::InvalidArgument, PAYLOAD_TOO_LARGE);
    assert_eq!(upload.status(), 413);
    assert_eq!(
        Error::new(Kind::InvalidArgument, VALIDATION_FAILED).public_message(),
        Some("One or more fields are not valid.")
    );

    assert_eq!(upload.with_status(422).with_status(200).status(), 422);
    assert_eq!(Error::new(Kind::Internal, PAYLOAD_TOO_LARGE).status(), 500);
}

#[test]
fn kind_only_errors_use_the_common_message() {
    let renderer = Renderer::new();
    for kind in Kind::ALL.iter().copied() {
        let rendered = renderer.render(&Error::from_kind(kind), &RenderContext::new());
        assert_eq!(rendered.detail, kind.default_message(), "{kind}");
    }
}

// This binary must register no error type, or the check finds application codes.
#[cfg(feature = "testkit")]
#[test]
#[should_panic(expected = "no application error codes found")]
fn a_test_binary_with_only_builtins_cannot_verify_application_codes() {
    use kelson_error::testkit;
    testkit::assert_unique_codes();
}
