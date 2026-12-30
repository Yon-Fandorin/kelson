//! Checks bearer credentials in the Authorization header.

#![cfg(test)]

use kelson_auth::{
    BearerToken, InvalidBearer, bearer_token,
    http::{HeaderMap, HeaderValue, header},
};

#[test]
fn bearer_scheme_ignores_case_and_preserves_the_token() {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_static("bEaReR   Az0-._~+/==="),
    );

    assert_eq!(bearer_token(&headers), Ok(Some("Az0-._~+/===")));
}

#[test]
fn a_missing_header_or_another_scheme_allows_a_fallback() {
    let mut headers = HeaderMap::new();
    assert_eq!(bearer_token(&headers), Ok(None));

    for value in ["Basic abc", "BearerExample abc"] {
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static(value));
        assert_eq!(bearer_token(&headers), Ok(None));
    }
}

#[test]
fn repeated_authorization_headers_fail_before_scheme_selection() {
    let mut headers = HeaderMap::new();
    headers.append(header::AUTHORIZATION, HeaderValue::from_static("Basic abc"));
    headers.append(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer private"),
    );

    let error = bearer_token(&headers).unwrap_err();
    assert_eq!(error.to_string(), "invalid bearer credentials");
    assert_eq!(format!("{error:?}"), "InvalidBearer");
}

#[test]
fn malformed_bearer_credentials_and_unreadable_headers_are_errors() {
    let mut headers = HeaderMap::new();
    for value in [
        "",
        "Bearer",
        "Bearer   ",
        "Bearer\tabc",
        "Bearer ==",
        "Bearer a=b",
        "Bearer a b",
        "Bearer a, Bearer b",
    ] {
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static(value));
        assert_eq!(bearer_token(&headers), Err(InvalidBearer), "{value:?}");
    }

    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_bytes(b"Bearer \xff").unwrap(),
    );
    assert_eq!(bearer_token(&headers), Err(InvalidBearer));
}

#[test]
fn a_token_is_accepted_if_a_request_can_carry_it_whatever_its_length() {
    for token in ["a", "Az0-._~+/==="] {
        assert!(BearerToken::new(token).is_ok(), "{token:?}");
    }

    for token in [
        "", "==", " a", "a ", "a b", "a=b", "Bearer a", "a\n", "토큰",
    ] {
        assert_eq!(
            BearerToken::new(token).unwrap_err(),
            InvalidBearer,
            "{token:?}"
        );
    }
}

#[test]
fn a_token_matches_only_one_bearer_header_with_the_same_bytes() {
    let token = BearerToken::new("aB.12=").unwrap();
    let mut headers = HeaderMap::new();
    assert!(!token.matches(&headers));

    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_static("bEaReR  aB.12="),
    );
    assert!(token.matches(&headers));

    for value in [
        "Basic aB.12=",
        "aB.12=",
        "Bearer ab.12=",
        "Bearer aB.13=",
        "Bearer aB.12",
        "Bearer aB.12==",
        "Bearer aB.12= x",
    ] {
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static(value));
        assert!(!token.matches(&headers), "{value:?}");
    }

    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer aB.12="),
    );
    headers.append(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer aB.12="),
    );
    assert!(!token.matches(&headers));
}

#[test]
fn debug_output_hides_the_token() {
    let token = BearerToken::new("private").unwrap();

    assert_eq!(format!("{token:?}"), "BearerToken { .. }");
}
