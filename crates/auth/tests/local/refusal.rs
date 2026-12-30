use kelson_auth::{
    Refusal,
    http::{Method, Request, Version},
};

use super::support::{APP, APP_ORIGIN, LOCAL, gate, listener, origin, peer, proxied, request};

#[test]
fn an_absolute_uri_is_refused_even_when_it_matches_host() {
    let request = Request::get("http://127.0.0.1:8000/")
        .header("host", LOCAL)
        .body(())
        .unwrap();

    assert_eq!(gate().check(peer(), &request), Err(Refusal::Target));
}

#[test]
fn a_connect_target_with_only_an_authority_is_refused() {
    let request = Request::connect(LOCAL)
        .header("host", LOCAL)
        .body(())
        .unwrap();

    assert_eq!(gate().check(peer(), &request), Err(Refusal::Target));
}

#[test]
fn a_path_and_an_asterisk_leave_the_destination_to_host() {
    for builder in [Request::get("/path"), Request::options("*")] {
        let request = builder.header("host", LOCAL).body(()).unwrap();
        let checked = gate().check(peer(), &request);
        assert_eq!(
            checked,
            listener("http://127.0.0.1:8000"),
            "{}",
            request.uri()
        );
    }
}

#[test]
fn the_target_is_checked_before_the_peer_and_host() {
    let request = Request::get("http://127.0.0.1:8080/")
        .version(Version::HTTP_2)
        .body(())
        .unwrap();
    let remote = "192.0.2.1:1234".parse().unwrap();
    for from in [remote, peer()] {
        assert_eq!(gate().check(from, &request), Err(Refusal::Target), "{from}");
    }
}

#[test]
fn a_peer_that_is_not_loopback_is_refused_before_checking_headers() {
    let gate = gate();
    let remote = "192.0.2.1:1234".parse().unwrap();
    for (host, origin) in [
        (LOCAL, "http://127.0.0.1:8000"),
        (APP, APP_ORIGIN),
        ("", APP_ORIGIN),
        ("other.example", "null"),
    ] {
        let fields = [("host", host), ("origin", origin)];
        for method in [Method::GET, Method::POST] {
            let checked = gate.check(remote, &request(method.clone(), &fields));
            assert_eq!(checked, Err(Refusal::Peer), "{method} {host}");
        }
    }
}

#[test]
fn a_destination_and_a_refusal_say_what_they_are() {
    let destination = listener("http://localhost:8000").unwrap();
    assert_eq!(destination.origin(), &origin("http://localhost:8000"));
    let destination = proxied(APP_ORIGIN).unwrap();
    assert_eq!(destination.origin(), &origin(APP_ORIGIN));

    // A server can log these messages, so each one names the cause.
    for (refusal, text) in [
        (Refusal::Target, "the request target has an authority"),
        (Refusal::Peer, "the peer is not a loopback address"),
        (Refusal::Host, "Host names no address of this service"),
        (
            Refusal::RewrittenHost,
            "Host names the listener on a request with a proxied Origin or a forwarding header",
        ),
        (
            Refusal::Origin,
            "Origin does not name the address that Host names",
        ),
        (
            Refusal::CrossSite,
            "Sec-Fetch-Site is invalid or disallowed for this request",
        ),
    ] {
        assert_eq!(refusal.to_string(), text, "{refusal:?}");
    }
}
