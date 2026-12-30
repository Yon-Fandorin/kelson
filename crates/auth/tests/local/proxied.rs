use kelson_auth::{LocalGate, Refusal, http::Method};

use super::support::{
    ALT_ORIGIN, APP, APP_ORIGIN, DEV_ORIGIN, LAN_ORIGIN, LOCAL, check, origin, peer, proxied,
    request,
};

#[test]
fn a_request_for_a_listed_origin_passes_as_proxied() {
    for (host, sent, expected) in [
        // One slash at the end of an Origin is dropped.
        (APP, "https://app.example.org/", APP_ORIGIN),
        (
            "App.Example.Org:443",
            "HTTPS://APP.EXAMPLE.ORG:443",
            APP_ORIGIN,
        ),
        ("app.example.org:8000", APP_ORIGIN, APP_ORIGIN),
        ("alt.example.org", ALT_ORIGIN, ALT_ORIGIN),
        ("lan.example.org:9000", LAN_ORIGIN, LAN_ORIGIN),
        ("localhost:5173", DEV_ORIGIN, DEV_ORIGIN),
    ] {
        let fields = [("host", host), ("origin", sent)];
        assert_eq!(
            check(Method::POST, &fields),
            proxied(expected),
            "{host} {sent}"
        );
    }

    let forwarded = [
        ("host", APP),
        ("origin", APP_ORIGIN),
        ("x-forwarded-for", "192.0.2.7"),
        ("x-forwarded-proto", "https"),
    ];
    assert_eq!(check(Method::POST, &forwarded), proxied(APP_ORIGIN));
}

#[test]
fn a_proxied_request_cannot_name_another_origin() {
    for origin in [
        "http://app.example.org",
        "https://app.example.org:8443",
        ALT_ORIGIN,
        "http://127.0.0.1:8000",
        "https://evil.example",
        "null",
    ] {
        let fields = [("host", APP), ("origin", origin)];
        for method in [Method::GET, Method::POST] {
            assert_eq!(
                check(method.clone(), &fields),
                Err(Refusal::Origin),
                "{method} {origin}"
            );
        }
    }

    let repeated = [
        ("host", APP),
        ("origin", APP_ORIGIN),
        ("origin", APP_ORIGIN),
    ];
    assert_eq!(
        check(Method::POST, &repeated),
        Err(Refusal::Origin),
        "two origins"
    );
}

#[test]
fn a_name_that_is_not_listed_is_refused() {
    for host in ["app.example.org.", "sub.app.example.org", "example.org"] {
        let fields = [("host", host)];
        assert_eq!(check(Method::GET, &fields), Err(Refusal::Host), "{host}");
    }
}

// A page that DNS leads to this listener under a listed name sends the port of the listener in
// Host, and no Origin when it reads.
#[test]
fn without_origin_a_proxied_host_cannot_change_ports() {
    for (method, host, expected) in [
        (Method::GET, APP, APP_ORIGIN),
        (Method::POST, APP, APP_ORIGIN),
        (Method::GET, "app.example.org:443", APP_ORIGIN),
        (Method::GET, "alt.example.org", ALT_ORIGIN),
        (Method::GET, "alt.example.org:8443", ALT_ORIGIN),
        (Method::GET, "lan.example.org:9000", LAN_ORIGIN),
    ] {
        let fields = [("host", host)];
        assert_eq!(
            check(method.clone(), &fields),
            proxied(expected),
            "{method} {host}"
        );
    }

    for host in [
        "app.example.org:8000",
        "app.example.org:9999",
        "app.example.org:80",
        "alt.example.org:443",
        "lan.example.org:8000",
    ] {
        let fields = [("host", host)];
        for method in [Method::GET, Method::HEAD, Method::POST] {
            assert_eq!(
                check(method.clone(), &fields),
                Err(Refusal::Host),
                "{method} {host}"
            );
        }
    }

    // An origin that has the port of the listener is served there.
    let listed = "http://app.example.org:8000";
    let gate = LocalGate::new(LOCAL.parse().unwrap())
        .unwrap()
        .proxied_origins([origin(APP_ORIGIN), origin(listed)]);
    let request = request(Method::GET, &[("host", "app.example.org:8000")]);
    let checked = gate.check(peer(), &request);
    assert_eq!(checked, proxied(listed));
}

// On this computer the port is all that tells two services apart, so it counts with an Origin too.
// A Host without a port names the default port of the origin's scheme.
#[test]
fn the_port_of_a_proxied_origin_on_this_computer_always_counts() {
    let address = "http://127.0.0.2:5173";
    let gate = LocalGate::new(LOCAL.parse().unwrap())
        .unwrap()
        .proxied_origins([address, DEV_ORIGIN, "https://localhost"].map(origin));
    for (host, listed) in [
        ("127.0.0.2:5173", address),
        ("localhost:5173", DEV_ORIGIN),
        ("localhost", "https://localhost"),
    ] {
        let request = request(Method::POST, &[("host", host), ("origin", listed)]);
        let checked = gate.check(peer(), &request);
        assert_eq!(checked, proxied(listed), "{host}");
    }

    for (host, listed) in [
        ("127.0.0.2:9999", address),
        ("127.0.0.2", address),
        ("localhost:5174", DEV_ORIGIN),
    ] {
        let request = request(Method::POST, &[("host", host), ("origin", listed)]);
        let checked = gate.check(peer(), &request);
        assert_eq!(checked, Err(Refusal::Host), "{host}");
    }
}

// Outside loopback a proxy may drop the port of Host for an IP address, as it may for a name.
#[test]
fn a_proxied_ip_address_outside_loopback_may_drop_its_port() {
    let listed = "https://192.0.2.7:8443";
    let gate = LocalGate::new(LOCAL.parse().unwrap())
        .unwrap()
        .proxied_origins([origin(listed)]);
    let request = request(Method::POST, &[("host", "192.0.2.7"), ("origin", listed)]);
    let checked = gate.check(peer(), &request);
    assert_eq!(checked, proxied(listed));
}

// Among matches for Host, the first HTTP origin wins, or the first listed if all use HTTPS.
#[test]
fn host_selects_by_port_then_prefers_http() {
    let origins = [
        "https://two.example.org",
        "http://two.example.org",
        "https://ports.example.org:8443",
        "https://ports.example.org",
        "https://first.example.org",
        "https://first.example.org:8443",
    ];
    let gate = LocalGate::new(LOCAL.parse().unwrap())
        .unwrap()
        .proxied_origins(origins.map(origin));
    for (host, expected) in [
        ("two.example.org", "http://two.example.org"),
        ("two.example.org:443", "https://two.example.org"),
        ("two.example.org:80", "http://two.example.org"),
        ("ports.example.org", "https://ports.example.org:8443"),
        ("ports.example.org:443", "https://ports.example.org"),
        ("ports.example.org:8443", "https://ports.example.org:8443"),
        ("first.example.org", "https://first.example.org"),
    ] {
        let checked = gate.check(peer(), &request(Method::GET, &[("host", host)]));
        assert_eq!(checked, proxied(expected), "{host}");
    }

    // An Origin picks among them.
    let fields = [
        ("host", "two.example.org"),
        ("origin", "https://two.example.org"),
    ];
    let checked = gate.check(peer(), &request(Method::POST, &fields));
    assert_eq!(checked, proxied("https://two.example.org"));
}

#[test]
fn a_later_call_adds_proxied_origins() {
    let gate = LocalGate::new(LOCAL.parse().unwrap())
        .unwrap()
        .proxied_origins([origin(APP_ORIGIN)])
        .proxied_origins([origin(ALT_ORIGIN)]);
    for (host, expected) in [(APP, APP_ORIGIN), ("alt.example.org", ALT_ORIGIN)] {
        let checked = gate.check(peer(), &request(Method::GET, &[("host", host)]));
        assert_eq!(checked, proxied(expected), "{host}");
    }
}
