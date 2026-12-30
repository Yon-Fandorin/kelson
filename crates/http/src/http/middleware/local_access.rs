//! Checks local access before probes and request admission.

use std::{fmt::Display, net::SocketAddr};

use axum::extract::{ConnectInfo, Request};
use kelson_auth::{Destination, LocalGate};

// Returns where a request that passes the local access check was sent. It logs why any other one
// is refused, which the response does not say.
pub fn check_local(request: &Request) -> Option<Destination> {
    let extensions = request.extensions();
    let (Some(gate), Some(ConnectInfo(peer))) = (
        extensions.get::<LocalGate>(),
        extensions.get::<ConnectInfo<SocketAddr>>(),
    ) else {
        log_refusal(&"the local gate or the peer address is missing");

        return None;
    };

    gate.check(*peer, request)
        .inspect_err(|refusal| log_refusal(refusal))
        .ok()
}

fn log_refusal(reason: &dyn Display) {
    tracing::debug!(target: "kelson_http::http", %reason, "local request refused");
}
