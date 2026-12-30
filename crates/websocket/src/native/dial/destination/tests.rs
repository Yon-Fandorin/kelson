use super::destination;
use crate::tungstenite::{http::Uri, stream::Mode};

#[test]
fn a_url_gives_the_host_to_look_up_and_the_port() {
    for (url, expected) in [
        ("ws://example.org/", ("example.org", 80)),
        ("ws://user@[::1]/rpc", ("::1", 80)),
        ("ws://user:secret@[::1]:9/rpc", ("::1", 9)),
    ] {
        let url = Uri::from_static(url);
        let (mode, host, port) = destination(&url, false).unwrap();
        assert!(matches!(mode, Mode::Plain), "{url}");
        assert_eq!((host, port), expected, "{url}");
    }
}

#[test]
fn a_wss_url_without_a_port_uses_port_443() {
    for (url, expected) in [
        ("wss://example.org/", ("example.org", 443)),
        ("wss://[::1]/rpc", ("::1", 443)),
    ] {
        let url = Uri::from_static(url);
        let (mode, host, port) = destination(&url, true).unwrap();
        assert!(matches!(mode, Mode::Tls), "{url}");
        assert_eq!((host, port), expected, "{url}");
    }
}
