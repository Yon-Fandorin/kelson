//! Checks that the local access check logs why it refuses a request.
//!
//! This is the only test of its binary: a test beside it could reach the log statement first
//! without a subscriber, which would keep it off.

#![cfg(test)]

use std::{
    fmt, mem,
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use axum::{Extension, Router, body::Body, extract::ConnectInfo, http::Request};
use kelson_http::{Http, LocalGate, lifecycle::Lifecycle};
use tower::ServiceExt;
use tracing::{
    Event, Level,
    field::{Field, Visit},
    subscriber::set_default,
};
use tracing_subscriber::{
    Layer, Registry,
    layer::{Context, SubscriberExt},
};

#[tokio::test]
async fn the_reason_of_a_refusal_is_logged_at_debug() {
    let refusals = Refusals::default();
    let _guard = set_default(Registry::default().with(refusals.clone()));
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(Router::new())
        .local_only()
        .into_router(lifecycle.handle());
    let gate = LocalGate::new("127.0.0.1:8080".parse().unwrap()).unwrap();
    let peer = ConnectInfo("127.0.0.1:50500".parse::<SocketAddr>().unwrap());
    let checked = router.clone().layer(Extension(gate)).layer(Extension(peer));

    for (service, uri, host, reason) in [
        (
            &router,
            "/",
            "127.0.0.1:8080",
            "the local gate or the peer address is missing",
        ),
        (
            &checked,
            "http://127.0.0.1:8080/",
            "127.0.0.1:8080",
            "the request target has an authority",
        ),
        (
            &checked,
            "/",
            "other.example",
            "Host names no address of this service",
        ),
    ] {
        let request = Request::get(uri)
            .header("host", host)
            .body(Body::empty())
            .unwrap();
        let response = service.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 403, "{reason}");

        let logged = mem::take(&mut *refusals.0.lock().unwrap());
        assert_eq!(logged, [(Level::DEBUG, reason.to_owned())]);
    }
}

// Level and reason of each event of the local access check.
#[derive(Clone, Default)]
struct Refusals(Arc<Mutex<Vec<(Level, String)>>>);

impl Layer<Registry> for Refusals {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, Registry>) {
        if event.metadata().target() == "kelson_http::http" {
            event.record(&mut Reason(*event.metadata().level(), self));
        }
    }
}

struct Reason<'a>(Level, &'a Refusals);

impl Visit for Reason<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "reason" {
            self.1
                .0
                .lock()
                .unwrap()
                .push((self.0, format!("{value:?}")));
        }
    }
}
