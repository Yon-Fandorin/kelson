use std::{
    io,
    net::{Ipv6Addr, SocketAddr, SocketAddrV6},
};

use kelson_auth::{
    LocalGate, Refusal,
    http::{HeaderValue, Method, header},
};

use super::support::{LOCAL, check, gate, listener, peer, request};

#[test]
fn new_refuses_non_loopback_or_unbound_listeners() {
    for address in ["0.0.0.0:80", "[::]:80", "192.0.2.1:8000", "127.0.0.1:0"] {
        let error = LocalGate::new(address.parse().unwrap()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{address}");
    }
}

#[test]
fn each_name_of_the_listener_passes_with_its_own_origin() {
    for (host, sent) in [
        // One slash at the end of an Origin is dropped.
        (LOCAL, "http://127.0.0.1:8000/"),
        ("localhost:8000", "http://localhost:8000"),
        ("LOCALHOST:8000", "http://localhost:8000"),
        ("[::1]:8000", "http://[::1]:8000"),
    ] {
        let fields = [("host", host), ("origin", sent)];
        assert_eq!(
            check(Method::POST, &fields),
            listener(sent),
            "{host} {sent}"
        );
    }
}

#[test]
fn a_listener_on_another_loopback_address_also_answers_to_it() {
    let bound = "127.0.0.2:8000".parse().unwrap();
    let gate = LocalGate::new(bound).unwrap();
    for host in [
        "127.0.0.2:8000",
        "127.0.0.1:8000",
        "localhost:8000",
        "[::1]:8000",
    ] {
        let checked = gate.check(peer(), &request(Method::GET, &[("host", host)]));
        assert_eq!(checked, listener(&format!("http://{host}")), "{host}");
    }
}

#[test]
fn port_80_may_be_omitted_from_host_and_origin() {
    for (bound, hosts, origins) in [
        (
            "127.0.0.1:80",
            ["127.0.0.1", "127.0.0.1:80"],
            ["http://127.0.0.1", "http://127.0.0.1:80"],
        ),
        (
            "[::1]:80",
            ["[::1]", "[::1]:80"],
            ["http://[::1]", "http://[::1]:80"],
        ),
    ] {
        let bound: SocketAddr = bound.parse().unwrap();
        let gate = LocalGate::new(bound).unwrap();

        for host in hosts {
            for named in origins {
                let request = request(Method::POST, &[("host", host), ("origin", named)]);
                let checked = gate.check(bound, &request);
                assert_eq!(checked, listener(named), "{host} {named}");
            }
        }
    }
}

#[test]
fn an_ipv6_scope_id_is_not_part_of_the_expected_host() {
    let bound = SocketAddrV6::new(Ipv6Addr::LOCALHOST, 8000, 0, 1);
    let gate = LocalGate::new(bound.into()).unwrap();
    let from = "[::1]:50100".parse().unwrap();

    let fields = [("host", "[::1]:8000"), ("origin", "http://[::1]:8000")];
    let checked = gate.check(from, &request(Method::POST, &fields));
    assert_eq!(checked, listener("http://[::1]:8000"));
}

#[test]
fn a_host_that_only_looks_like_the_listener_is_refused() {
    for host in [
        "127.0.0.1:8001",
        "localhost",
        "localhost:5174",
        "127.0.0.2:8000",
        "127.1:8000",
        "localhost.:8000",
        "app.localhost:8000",
        "[::ffff:127.0.0.1]:8000",
        "127.0.0.1:8000@other.example",
        "127.0.0.1:8000/",
        "app.example.org/",
        "",
    ] {
        let fields = [("host", host)];
        assert_eq!(check(Method::GET, &fields), Err(Refusal::Host), "{host}");
    }

    assert_eq!(check(Method::GET, &[]), Err(Refusal::Host), "no Host");

    let repeated = [("host", LOCAL), ("host", LOCAL)];
    assert_eq!(
        check(Method::GET, &repeated),
        Err(Refusal::Host),
        "two Hosts"
    );
}

// A page that a DNS name leads to this listener sends that name as `Host`.
#[test]
fn a_name_that_leads_here_by_dns_rebinding_is_refused() {
    let host = "rebound.example:8000";
    for (method, extra) in [
        (Method::GET, ("sec-fetch-site", "same-origin")),
        (Method::POST, ("origin", "http://rebound.example:8000")),
    ] {
        let fields = [("host", host), extra];
        assert_eq!(check(method, &fields), Err(Refusal::Host), "{extra:?}");
    }
}

#[test]
fn an_origin_other_than_the_one_host_names_is_refused() {
    for (host, origin) in [
        (LOCAL, "http://localhost:8000"),
        (LOCAL, "https://127.0.0.1:8000"),
        (LOCAL, "http://127.0.0.1:8001"),
        (LOCAL, "http://127.0.0.1"),
        (LOCAL, "http://127.0.0.2:8000"),
        (LOCAL, "http://127.0.0.1:8000//"),
        (LOCAL, "http://127.0.0.1:8000/page"),
        (LOCAL, "http://127.0.0.1:8000@other.example"),
        (LOCAL, "http://other.example:8000"),
        (LOCAL, ""),
        ("localhost:8000", "http://[::1]:8000"),
    ] {
        // A read that names an origin is held to it like any other request.
        let fields = [
            ("host", host),
            ("origin", origin),
            ("sec-fetch-site", "same-origin"),
        ];
        for method in [Method::GET, Method::POST] {
            assert_eq!(
                check(method.clone(), &fields),
                Err(Refusal::Origin),
                "{method} {host} {origin}"
            );
        }
    }

    let origin = "http://127.0.0.1:8000";
    let repeated = [("host", LOCAL), ("origin", origin), ("origin", origin)];
    assert_eq!(
        check(Method::GET, &repeated),
        Err(Refusal::Origin),
        "two origins"
    );
}

#[test]
fn an_origin_that_is_not_text_is_refused() {
    let mut request = request(Method::GET, &[("host", LOCAL)]);
    let origin = HeaderValue::from_bytes(b"\xff").unwrap();
    request.headers_mut().insert(header::ORIGIN, origin);
    let checked = gate().check(peer(), &request);
    assert_eq!(checked, Err(Refusal::Origin));
}
