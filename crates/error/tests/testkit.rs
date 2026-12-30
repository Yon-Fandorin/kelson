//! Checks for unique codes, error results and HTTP Problem Details.

#![cfg(all(feature = "testkit", feature = "derive"))]

use kelson_error::{Error, assert_code};

#[derive(Debug, Error)]
enum TestkitError {
    #[error(Internal, "broken")]
    Broken,
}

impl TestkitError {
    fn code(&self) -> &'static str {
        "unrelated.code"
    }
}

kelson_error::assert_unique_codes!();

#[test]
fn assert_code_uses_the_domain_code_even_when_borrowed() {
    let domain: Result<(), TestkitError> = Err(TestkitError::Broken);
    assert_eq!(TestkitError::Broken.code(), "unrelated.code");
    assert_code!(domain.as_ref(), TestkitError::BROKEN);
    assert_code!(domain.map_err(Error::from), "testkit.broken");
}

#[test]
#[should_panic(expected = "unexpected error")]
fn borrowed_errors_ignore_an_unrelated_code_method() {
    let result: Result<(), TestkitError> = Err(TestkitError::Broken);
    assert_code!(result.as_ref(), "unrelated.code");
}

#[test]
#[should_panic(expected = "got Ok")]
fn assert_code_rejects_a_success() {
    let result: Result<(), TestkitError> = Ok(());
    assert_code!(result, TestkitError::BROKEN);
}

#[cfg(feature = "axum")]
#[test]
fn problem_assertion_checks_the_actual_body_and_status() {
    use std::panic::catch_unwind;

    use axum::http::Response;
    use kelson_error::testkit::assert_problem;

    let respond = |status: u16, content_type: &str, body: &'static str| {
        Response::builder()
            .status(status)
            .header("content-type", content_type)
            .body(body)
            .unwrap()
    };

    let problem = "application/problem+json";
    let body = r#"{"code":"testkit.broken","detail":"Internal error","status":500}"#;
    assert_problem(&respond(500, problem, body), TestkitError::BROKEN);
    assert!(catch_unwind(|| assert_problem(&respond(500, problem, body), "other.code")).is_err());

    // Each response is wrong in one way only, and the failure shows the wrong value.
    for (case, status, content_type, body, actual) in [
        ("conflicting status", 502, problem, body, "502"),
        (
            "content type",
            500,
            "application/json",
            body,
            "application/json",
        ),
        ("not JSON", 500, problem, "<h1>Oops</h1>", "<h1>Oops</h1>"),
        (
            "missing detail",
            500,
            problem,
            r#"{"code":"testkit.broken"}"#,
            r#"{"code":"testkit.broken"}"#,
        ),
        (
            "numeric detail",
            500,
            problem,
            r#"{"code":"testkit.broken","detail":1}"#,
            r#""detail":1"#,
        ),
        (
            "success status",
            200,
            problem,
            r#"{"code":"testkit.broken","detail":"ok"}"#,
            "200 OK",
        ),
    ] {
        let Err(panic) = catch_unwind(|| {
            assert_problem(&respond(status, content_type, body), TestkitError::BROKEN);
        }) else {
            panic!("{case} was accepted");
        };

        let message = panic.downcast_ref::<String>().map_or_else(
            || panic.downcast_ref::<&str>().copied().unwrap_or_default(),
            String::as_str,
        );
        assert!(message.contains(actual), "{case}: {message}");
    }
}
