use std::{fmt, sync::Arc};

use axum::{
    extract::Request,
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use kelson_lifecycle::Phase;

#[derive(Clone, Debug)]
pub enum Health {
    Enabled(Option<ReadyCheck>),
    Disabled,
}

// The application's readiness check, shared with the probe.
#[derive(Clone)]
pub struct ReadyCheck(Arc<dyn Fn() -> bool + Send + Sync>);

impl ReadyCheck {
    pub fn new(check: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(check))
    }

    fn passes(&self) -> bool {
        (self.0)()
    }
}

impl fmt::Debug for ReadyCheck {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadyCheck").finish_non_exhaustive()
    }
}

pub fn probe(request: &Request, phase: Phase, ready: Option<&ReadyCheck>) -> Option<Response> {
    let path = request.uri().path();
    if !matches!(path, "/health/live" | "/health/startup" | "/health/ready") {
        return None;
    }

    let mut response = if !matches!(*request.method(), Method::GET | Method::HEAD) {
        (
            StatusCode::METHOD_NOT_ALLOWED,
            [(header::ALLOW, "GET, HEAD")],
        )
            .into_response()
    } else if healthy(path, phase, ready) {
        StatusCode::OK.into_response()
    } else {
        StatusCode::SERVICE_UNAVAILABLE.into_response()
    };

    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );

    Some(response)
}

// Answers one probe. The application's check runs last, and only for a
// readiness probe of a ready lifecycle.
fn healthy(path: &str, phase: Phase, ready: Option<&ReadyCheck>) -> bool {
    match path {
        "/health/startup" => phase != Phase::Starting,
        "/health/ready" => phase == Phase::Ready && ready.is_none_or(ReadyCheck::passes),
        _ => true,
    }
}
