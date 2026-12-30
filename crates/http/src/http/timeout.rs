//! The route layer that changes an admitted request's deadline.

use std::{
    convert::Infallible,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use axum::{
    extract::Request,
    response::{IntoResponse, Response},
};
use pin_project_lite::pin_project;
use tower::{Layer, Service};

use super::{context::Admitted, deadline::timed_out};

/// Layer that replaces the 30 second request timeout of the routes under it.
///
/// The timeout covers the request from its admission by [`Http`](crate::Http) through response
/// creation, including reading the body and the layers of the router around this one. Of
/// several layers around a handler, the innermost decides. Until a request reaches the
/// layer, the timeout set further out applies, or 30 seconds without one. Put the layer
/// outside an authentication layer that may take longer than that.
///
/// A request that has already run for `timeout` when it reaches the layer gets 504 without
/// reaching the handler, so a zero timeout answers every request that reaches it with 504.
/// A timeout too long to represent never expires. The shutdown deadline still ends the
/// request.
///
/// Add it to the routes given to [`Http::new`](crate::Http::new). It has no effect in
/// [`Http::layer`](crate::Http::layer), on the router that
/// [`Http::into_router`](crate::Http::into_router) returns, or on a router without `Http`. A body
/// that the handler moves into its response or a spawned task is outside the timeout.
///
/// ```
/// use std::time::Duration;
///
/// use kelson_http::{
///     Http, RequestTimeout,
///     axum::{Router, body::Bytes, extract::DefaultBodyLimit, routing::post},
/// };
///
/// let limits = (
///     DefaultBodyLimit::max(16 * 1024 * 1024),
///     RequestTimeout::new(Duration::from_secs(60)),
/// );
/// let import = post(|file: Bytes| async move { file.len().to_string() });
/// let routes: Router = Router::new().route("/import", import.layer(limits));
/// let http = Http::new(routes);
/// ```
#[derive(Clone, Copy, Debug)]
#[must_use]
pub struct RequestTimeout {
    timeout: Duration,
}

impl RequestTimeout {
    /// Creates a layer that lets each request take `timeout`.
    pub const fn new(timeout: Duration) -> Self {
        Self { timeout }
    }
}

impl<S> Layer<S> for RequestTimeout {
    type Service = RequestTimeoutService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        RequestTimeoutService {
            inner,
            timeout: self.timeout,
        }
    }
}

/// Service of [`RequestTimeout`].
#[derive(Clone, Copy, Debug)]
pub struct RequestTimeoutService<S> {
    inner: S,
    timeout: Duration,
}

impl<S> Service<Request> for RequestTimeoutService<S>
where
    S: Service<Request, Response = Response, Error = Infallible>,
{
    type Error = Infallible;
    type Future = RequestTimeoutFuture<S::Future>;
    type Response = Response;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        if let Some(Admitted { deadline, .. }) = request.extensions().get::<Admitted>() {
            deadline.set_timeout(self.timeout);
            // `Http` checks the deadline before it polls this request again, which is too
            // late for a handler that finishes in its first poll.
            if deadline.has_passed() {
                return RequestTimeoutFuture::Late;
            }
        }

        RequestTimeoutFuture::Route {
            future: self.inner.call(request),
        }
    }
}

pin_project! {
    /// Future of [`RequestTimeoutService`].
    #[derive(Debug)]
    #[non_exhaustive]
    #[project = Projection]
    pub enum RequestTimeoutFuture<F> {
        /// The route handles the request.
        Route {
            #[pin]
            future: F,
        },

        /// The timeout had passed when the request reached the layer, which answers with 504.
        Late,
    }
}

impl<F> Future for RequestTimeoutFuture<F>
where
    F: Future<Output = Result<Response, Infallible>>,
{
    type Output = Result<Response, Infallible>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match self.project() {
            Projection::Route { future } => future.poll(cx),
            Projection::Late => Poll::Ready(Ok(timed_out().into_response())),
        }
    }
}
