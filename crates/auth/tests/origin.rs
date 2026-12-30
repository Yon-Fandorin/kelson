//! Checks how the [`Origin`] type reads, compares and writes addresses.

#![cfg(test)]

use kelson_auth::Origin;

#[test]
fn two_spellings_of_one_origin_are_equal_and_written_one_way() {
    for (text, written) in [
        ("HTTPS://App.Example.org:443", "https://app.example.org"),
        ("Http://app.example.org:80", "http://app.example.org"),
        ("https://app.example.org:80", "https://app.example.org:80"),
        ("http://app.example.org:443", "http://app.example.org:443"),
        ("http://localhost:05173", "http://localhost:5173"),
        ("http://[0:0::1]", "http://[::1]"),
        ("https://App.Example.org/", "https://app.example.org"),
        ("http://[::1]:8000/", "http://[::1]:8000"),
        ("http://192.0.2.7:8000", "http://192.0.2.7:8000"),
        (
            "https://xn--bj0bj06e.example",
            "https://xn--bj0bj06e.example",
        ),
        ("https://my_app.example", "https://my_app.example"),
        ("http://Web1:8000", "http://web1:8000"),
        ("http://0xshop:8080", "http://0xshop:8080"),
        ("https://app.0XTest", "https://app.0xtest"),
    ] {
        let parsed: Origin = text.parse().unwrap();
        assert_eq!(parsed.to_string(), written, "{text}");
        assert_eq!(parsed, written.parse().unwrap(), "{text}");
        assert_eq!(parsed.is_https(), written.starts_with("https"), "{text}");
    }

    // The scheme, the name and the port each tell origins apart.
    let app: Origin = "https://app.example.org".parse().unwrap();
    for other in [
        "http://app.example.org",
        "https://other.example.org",
        "https://app.example.org:8443",
    ] {
        assert_ne!(app, other.parse().unwrap(), "{other}");
    }
}

#[test]
fn a_text_that_is_not_an_origin_is_refused_with_its_reason() {
    let scheme = "expected http:// or https:// before the host";
    let path = "expected no path, query or fragment";
    let host = "expected a host name or an IP address";
    let port = "expected a port from 1 to 65535";
    let long_label = format!("https://{}.example", "a".repeat(64));
    let long_name = format!("https://{}", ["abcdefg"; 32].join("."));
    for (text, reason) in [
        ("app.example.org", scheme),
        ("null", scheme),
        ("", scheme),
        ("ftp://a.example", scheme),
        ("ws://a.example", scheme),
        (" https://a.example", scheme),
        ("chrome-extension://abc", scheme),
        ("https://app.example.org//", path),
        ("https://a.example/?q", path),
        ("https:///", host),
        ("https://a.example/page", path),
        ("https://a.example?q", path),
        ("https://a.example#top", path),
        ("https://a.example\\", path),
        ("https://user@a.example", "expected no user name"),
        ("https://*.example.org", "wildcards are not supported"),
        (
            "https://한글.example",
            "write the host name in its ASCII (xn--) form",
        ),
        ("https://", host),
        ("https://a.example.", host),
        ("https://a..example", host),
        ("https://a example", host),
        ("https://a.example ", host),
        ("http://127.1", host),
        ("http://127.0.0.1.", host),
        ("http://127.000.000.001", host),
        ("http://0x7f000001", host),
        ("http://0X7F000001", host),
        ("http://256.0.0.1", host),
        ("http://::1", host),
        ("http://[::1", host),
        ("http://[::1]x", host),
        ("http://[127.0.0.1]", host),
        (long_label.as_str(), host),
        (long_name.as_str(), host),
        ("https://a.example:", port),
        ("https://a.example:0", port),
        ("https://a.example:65536", port),
        ("https://a.example:+80", port),
        ("https://a.example:80:80", port),
    ] {
        let error = text.parse::<Origin>().unwrap_err();
        assert_eq!(error.reason(), reason, "{text}");
        assert_eq!(error.to_string(), reason, "{text}");
    }
}

#[test]
fn the_refusal_of_a_text_does_not_repeat_it() {
    let error = "https://user:hunter2@a.example"
        .parse::<Origin>()
        .unwrap_err();
    assert!(!format!("{error} {error:?}").contains("hunter2"));
}
