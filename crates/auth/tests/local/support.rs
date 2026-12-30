use std::net::SocketAddr;

use kelson_auth::{
    Destination, LocalGate, Origin, Refusal,
    http::{Method, Request},
};

pub const LOCAL: &str = "127.0.0.1:8000";

pub const APP: &str = "app.example.org";

pub const APP_ORIGIN: &str = "https://app.example.org";

pub const ALT_ORIGIN: &str = "https://alt.example.org:8443";

pub const LAN_ORIGIN: &str = "http://lan.example.org:9000";

pub const DEV_ORIGIN: &str = "http://localhost:5173";

pub fn gate() -> LocalGate {
    let origins = [APP_ORIGIN, ALT_ORIGIN, LAN_ORIGIN, DEV_ORIGIN].map(origin);

    LocalGate::new(LOCAL.parse().unwrap())
        .unwrap()
        .proxied_origins(origins)
}

// Checks a request from a loopback peer.
pub fn check(method: Method, fields: &[(&'static str, &str)]) -> Result<Destination, Refusal> {
    gate().check(peer(), &request(method, fields))
}

pub fn peer() -> SocketAddr {
    "127.0.0.1:52001".parse().unwrap()
}

pub fn request(method: Method, fields: &[(&'static str, &str)]) -> Request<()> {
    let mut builder = Request::builder().method(method);
    for &(name, value) in fields {
        builder = builder.header(name, value);
    }

    builder.body(()).unwrap()
}

pub fn origin(text: &str) -> Origin {
    text.parse().unwrap()
}

pub fn listener(text: &str) -> Result<Destination, Refusal> {
    Ok(Destination::Listener(origin(text)))
}

pub fn proxied(text: &str) -> Result<Destination, Refusal> {
    Ok(Destination::Proxied(origin(text)))
}
