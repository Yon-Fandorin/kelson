//! The lifecycle and deadline of an admitted request.

use std::time::Duration;

use axum::{
    extract::FromRequestParts,
    http::request,
    response::{IntoResponse, Response},
};
use kelson_error::Error;
use kelson_lifecycle::Handle;

use super::deadline::Deadline;

/// Extractor for the request deadline and the server's lifecycle.
///
/// Available after [`Http`](crate::Http) admits the request. Extraction returns
/// 500 on a router without `Http` or in [`Http::layer`](crate::Http::layer).
///
/// ```
/// use std::convert::Infallible;
///
/// use futures_util::{Stream, StreamExt};
/// use kelson_http::{RequestContext, axum::response::{IntoResponse, sse::{Event, Sse}}};
///
/// fn events(
///     ctx: RequestContext,
///     updates: impl Stream<Item = Result<Event, Infallible>> + Send + 'static,
/// ) -> impl IntoResponse {
///     Sse::new(updates.take_until(async move { ctx.lifecycle().closed().await }))
/// }
/// ```
#[derive(Clone, Debug)]
pub struct RequestContext(Admitted);

impl RequestContext {
    /// Returns the time left to produce a response, including any change
    /// made by [`RequestTimeout`](crate::RequestTimeout) since admission.
    ///
    /// Returns [`Duration::ZERO`] once the deadline passes and `None` if the
    /// deadline is too far away to represent. The timeout ends at response
    /// creation and does not limit streaming.
    pub fn remaining(&self) -> Option<Duration> {
        self.0.deadline.remaining()
    }

    /// Returns the server's lifecycle handle. A stream can wait for
    /// [`Handle::closed`] to end when the server stops accepting requests.
    pub fn lifecycle(&self) -> &Handle {
        &self.0.lifecycle
    }
}

impl<S: Send + Sync> FromRequestParts<S> for RequestContext {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Admitted>()
            .cloned()
            .map(Self)
            .ok_or_else(|| Error::msg("no HTTP lifecycle configured").into_response())
    }
}

// Keep the extension private so a context from another request cannot replace it.
#[derive(Clone, Debug)]
pub struct Admitted {
    pub deadline: Deadline,
    pub lifecycle: Handle,
}
