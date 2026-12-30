//! Checks the Origin of a request against an explicit list.

#![cfg(test)]

use kelson_auth::{
    Origin, allows_origin,
    http::{HeaderMap, HeaderValue, header},
};

#[test]
fn explicit_origins_match_without_requiring_a_host() {
    let allowed = origins(["http://localhost:8080", "https://ui.example"]);
    let mut headers = HeaderMap::new();

    for origin in [
        "http://localhost:8080",
        "https://ui.example",
        "https://UI.example",
        "https://ui.example:443",
        "https://ui.example/",
    ] {
        headers.insert(header::ORIGIN, HeaderValue::from_static(origin));
        assert!(allows_origin(&headers, &allowed), "{origin}");
    }

    for origin in [
        "https://ui.example//",
        "http://ui.example",
        "https://localhost:8080",
        "https://ui",
        "http://localhost",
        "http://localhost:8081",
    ] {
        headers.insert(header::ORIGIN, HeaderValue::from_static(origin));
        assert!(!allows_origin(&headers, &allowed), "{origin}");
    }

    headers.insert(header::ORIGIN, HeaderValue::from_bytes(b"\xff").unwrap());
    assert!(!allows_origin(&headers, &allowed));
}

#[test]
fn a_repeated_origin_is_refused_even_on_a_websocket_upgrade() {
    let allowed = origins(["https://ui.example"]);
    let origin = HeaderValue::from_static("https://ui.example");
    let mut headers = HeaderMap::new();

    headers.append(header::ORIGIN, origin.clone());
    headers.append(header::ORIGIN, origin);
    assert!(!allows_origin(&headers, &allowed));

    // Two Origin headers must not count as a missing Origin on an upgrade.
    headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    assert!(!allows_origin(&headers, &allowed));
}

#[test]
fn only_a_websocket_upgrade_may_leave_origin_out() {
    let mut headers = HeaderMap::new();
    // The request of an image or script tag on another site has neither header.
    assert!(!allows_origin(&headers, &origins(["https://ui.example"])));

    for protocol in ["websocket", "WebSocket"] {
        headers.insert(header::UPGRADE, HeaderValue::from_static(protocol));
        assert!(allows_origin(&headers, &[]), "{protocol}");
    }

    for protocol in ["", "h2c", "websocket, h2c"] {
        headers.insert(header::UPGRADE, HeaderValue::from_static(protocol));
        assert!(!allows_origin(&headers, &[]), "{protocol}");
    }

    let websocket = HeaderValue::from_static("websocket");
    headers.insert(header::UPGRADE, websocket.clone());
    headers.append(header::UPGRADE, websocket);
    assert!(!allows_origin(&headers, &[]), "two Upgrade headers");
}

#[test]
fn a_supplied_origin_must_match_the_allowlist_even_on_an_upgrade() {
    let allowed = origins(["https://ui.example"]);
    let listed = HeaderValue::from_static("https://ui.example");
    let mut headers = HeaderMap::new();
    headers.insert(header::ORIGIN, listed);
    assert!(!allows_origin(&headers, &[]));

    headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    assert!(allows_origin(&headers, &allowed));
    assert!(!allows_origin(&headers, &[]));

    for origin in [&b"https://other.example"[..], b"null", b"", b"\xff"] {
        headers.insert(header::ORIGIN, HeaderValue::from_bytes(origin).unwrap());
        assert!(!allows_origin(&headers, &allowed), "{origin:?}");
    }
}

fn origins<const N: usize>(texts: [&str; N]) -> [Origin; N] {
    texts.map(|text| text.parse().unwrap())
}
