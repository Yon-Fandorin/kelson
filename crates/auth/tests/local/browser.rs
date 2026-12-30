use kelson_auth::{Refusal, http::Method};

use super::support::{ALT_ORIGIN, APP, APP_ORIGIN, LOCAL, check, listener, proxied};

const NAVIGATE: (&str, &str) = ("sec-fetch-mode", "navigate");

const DOCUMENT: (&str, &str) = ("sec-fetch-dest", "document");

// Browsers send Origin with every write, so a write without it comes from a program.
#[test]
fn reads_and_writes_may_omit_origin() {
    // PUT covers a write that an HTML form cannot send.
    for method in [Method::GET, Method::HEAD, Method::POST, Method::PUT] {
        for fields in [
            &[("host", LOCAL)][..],
            &[("host", LOCAL), ("sec-fetch-site", "none")],
            &[("host", LOCAL), ("sec-fetch-site", "same-origin")],
        ] {
            assert_eq!(
                check(method.clone(), fields),
                listener("http://127.0.0.1:8000"),
                "{method} {fields:?}"
            );
        }
    }
}

#[test]
fn another_site_needs_an_origin_unless_it_opens_a_page() {
    // `same-site` covers a page served by another port of this address.
    for site in [
        "same-site",
        "cross-site",
        "",
        "Same-Origin",
        "none, same-origin",
        "unheard-of",
    ] {
        let fields = [("host", LOCAL), ("sec-fetch-site", site)];
        for method in [Method::GET, Method::HEAD, Method::POST] {
            assert_eq!(
                check(method.clone(), &fields),
                Err(Refusal::CrossSite),
                "{method} {site:?}"
            );
        }
    }

    for second in ["same-origin", "cross-site"] {
        let fields = [
            ("host", LOCAL),
            ("sec-fetch-site", "same-origin"),
            ("sec-fetch-site", second),
        ];
        assert_eq!(
            check(Method::GET, &fields),
            Err(Refusal::CrossSite),
            "two: {second}"
        );
    }
}

#[test]
fn a_link_from_another_site_can_open_a_page() {
    for site in ["cross-site", "same-site"] {
        for (host, expected) in [
            (LOCAL, listener("http://127.0.0.1:8000")),
            (APP, proxied(APP_ORIGIN)),
        ] {
            let fields = [("host", host), ("sec-fetch-site", site), NAVIGATE, DOCUMENT];
            assert_eq!(check(Method::GET, &fields), expected, "{site} {host}");
        }
    }

    // A supplied Origin must match Host even on a page navigation.
    let fields = [
        ("host", APP),
        ("sec-fetch-site", "cross-site"),
        NAVIGATE,
        DOCUMENT,
        ("origin", ALT_ORIGIN),
    ];
    assert_eq!(check(Method::GET, &fields), Err(Refusal::Origin));
}

#[test]
fn another_site_can_open_only_a_whole_page() {
    for (method, mode, dest) in [
        (Method::GET, NAVIGATE, ("sec-fetch-dest", "iframe")),
        (Method::GET, NAVIGATE, ("sec-fetch-dest", "image")),
        (Method::GET, ("sec-fetch-mode", "no-cors"), DOCUMENT),
        (Method::GET, ("sec-fetch-mode", "cors"), DOCUMENT),
        (Method::GET, ("sec-fetch-mode", "websocket"), DOCUMENT),
        (Method::HEAD, NAVIGATE, DOCUMENT),
        (Method::POST, NAVIGATE, DOCUMENT),
    ] {
        for site in ["cross-site", "same-site"] {
            let fields = [("host", APP), ("sec-fetch-site", site), mode, dest];
            assert_eq!(
                check(method.clone(), &fields),
                Err(Refusal::CrossSite),
                "{method} {fields:?}"
            );
        }
    }

    let cross_site = ("sec-fetch-site", "cross-site");
    for second in [
        cross_site,
        ("sec-fetch-mode", "no-cors"),
        ("sec-fetch-dest", "iframe"),
    ] {
        let fields = [("host", APP), cross_site, NAVIGATE, DOCUMENT, second];
        assert_eq!(
            check(Method::GET, &fields),
            Err(Refusal::CrossSite),
            "two {second:?}"
        );
    }

    let fields = [
        ("host", APP),
        ("sec-fetch-site", "unheard-of"),
        NAVIGATE,
        DOCUMENT,
    ];
    assert_eq!(
        check(Method::GET, &fields),
        Err(Refusal::CrossSite),
        "unknown site"
    );

    for only in [NAVIGATE, DOCUMENT] {
        let fields = [("host", APP), cross_site, only];
        assert_eq!(
            check(Method::GET, &fields),
            Err(Refusal::CrossSite),
            "only {only:?}"
        );
    }
}

#[test]
fn a_null_origin_that_the_same_origin_sent_counts_as_none() {
    let withheld = [("origin", "null"), ("sec-fetch-site", "same-origin")];
    for (host, expected) in [
        (LOCAL, listener("http://127.0.0.1:8000")),
        (APP, proxied(APP_ORIGIN)),
    ] {
        for method in [Method::GET, Method::POST] {
            let fields = [&[("host", host)][..], &withheld].concat();
            assert_eq!(check(method.clone(), &fields), expected, "{method} {host}");
        }
    }

    // It counts as no Origin, so the port of Host has to be that of the origin.
    let fields = [&[("host", "app.example.org:8000")][..], &withheld].concat();
    assert_eq!(check(Method::POST, &fields), Err(Refusal::Host));

    for (case, extra) in [
        ("no Sec-Fetch-Site", &[("origin", "null")][..]),
        (
            "none",
            &[("origin", "null"), ("sec-fetch-site", "none")][..],
        ),
        (
            "same-site",
            &[("origin", "null"), ("sec-fetch-site", "same-site")][..],
        ),
        (
            "cross-site",
            &[("origin", "null"), ("sec-fetch-site", "cross-site")][..],
        ),
        (
            "two Origins",
            &[
                ("origin", "null"),
                ("origin", "null"),
                ("sec-fetch-site", "same-origin"),
            ][..],
        ),
        (
            "two Sec-Fetch-Site",
            &[
                ("origin", "null"),
                ("sec-fetch-site", "same-origin"),
                ("sec-fetch-site", "same-origin"),
            ][..],
        ),
    ] {
        for host in [LOCAL, APP] {
            let fields = [&[("host", host)], extra].concat();
            assert_eq!(
                check(Method::POST, &fields),
                Err(Refusal::Origin),
                "{case} {host}"
            );
        }
    }
}

#[test]
fn upgrades_follow_the_same_host_and_origin_rules() {
    let websocket = ("upgrade", "websocket");
    for (host, expected) in [
        (LOCAL, listener("http://127.0.0.1:8000")),
        (APP, proxied(APP_ORIGIN)),
    ] {
        for upgrade in [websocket, ("upgrade", "h2c")] {
            let fields = [("host", host), upgrade];
            assert_eq!(check(Method::GET, &fields), expected, "{host} {upgrade:?}");
        }

        for site in ["same-site", "cross-site"] {
            let fields = [("host", host), websocket, ("sec-fetch-site", site)];
            let checked = check(Method::GET, &fields);
            assert_eq!(checked, Err(Refusal::CrossSite), "{host} {site}");
        }
    }

    let wrong_port = [("host", "app.example.org:8000"), websocket];
    assert_eq!(check(Method::GET, &wrong_port), Err(Refusal::Host));

    let wrong_origin = [("host", APP), websocket, ("origin", ALT_ORIGIN)];
    assert_eq!(check(Method::GET, &wrong_origin), Err(Refusal::Origin));
}
