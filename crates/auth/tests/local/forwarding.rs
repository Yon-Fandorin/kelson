//! Checks how proxied origins affect requests that name the listener.

use kelson_auth::{LocalGate, Refusal, http::Method};

use super::support::{APP, APP_ORIGIN, LOCAL, check, listener, origin, peer, request};

// A proxy that puts the address of the listener in Host makes a request from outside name it.
#[test]
fn a_gate_with_proxied_origins_refuses_a_forwarded_request_to_the_listener() {
    for forwarding in [
        ("forwarded", "for=192.0.2.7"),
        ("via", "1.1 proxy"),
        ("x-real-ip", "192.0.2.7"),
        ("x-forwarded-for", "192.0.2.7"),
        ("x-forwarded-host", APP),
        ("x-forwarded-proto", "https"),
        ("x-forwarded-server", APP),
    ] {
        let fields = [("host", LOCAL), forwarding];
        for method in [Method::GET, Method::POST] {
            assert_eq!(
                check(method.clone(), &fields),
                Err(Refusal::RewrittenHost),
                "{method} {forwarding:?}"
            );
        }
    }

    // An Origin of the listener does not undo what the header says.
    let own = [
        ("host", LOCAL),
        ("origin", "http://127.0.0.1:8000"),
        ("x-forwarded-for", "192.0.2.7"),
    ];
    assert_eq!(
        check(Method::POST, &own),
        Err(Refusal::RewrittenHost),
        "the listener's origin"
    );

    let withheld = [
        ("host", LOCAL),
        ("origin", "null"),
        ("sec-fetch-site", "same-origin"),
        ("x-forwarded-for", "192.0.2.7"),
    ];
    assert_eq!(
        check(Method::POST, &withheld),
        Err(Refusal::RewrittenHost),
        "a withheld origin"
    );

    // Without such a header only Origin can show it.
    let listed = [("host", LOCAL), ("origin", APP_ORIGIN)];
    assert_eq!(
        check(Method::POST, &listed),
        Err(Refusal::RewrittenHost),
        "a listed origin"
    );

    let unlisted = [("host", LOCAL), ("origin", "https://evil.example")];
    assert_eq!(
        check(Method::POST, &unlisted),
        Err(Refusal::Origin),
        "another origin"
    );
}

#[test]
fn an_origin_of_the_listener_may_also_be_listed() {
    let own = "http://127.0.0.1:8000";
    let gate = LocalGate::new(LOCAL.parse().unwrap())
        .unwrap()
        .proxied_origins([origin(own)]);
    let request = request(Method::POST, &[("host", LOCAL), ("origin", own)]);
    assert_eq!(gate.check(peer(), &request), listener(own));
}

#[test]
fn a_gate_without_proxied_origins_ignores_forwarding_headers() {
    let gate = LocalGate::new(LOCAL.parse().unwrap()).unwrap();
    let fields = [
        ("host", LOCAL),
        ("x-forwarded-for", "127.0.0.1"),
        ("forwarded", "for=127.0.0.1"),
    ];
    for method in [Method::GET, Method::POST] {
        let checked = gate.check(peer(), &request(method.clone(), &fields));
        assert_eq!(checked, listener("http://127.0.0.1:8000"), "{method}");
    }

    // No name but the listener's own is accepted.
    let named = request(Method::GET, &[("host", APP), ("origin", APP_ORIGIN)]);
    assert_eq!(gate.check(peer(), &named), Err(Refusal::Host));
}
