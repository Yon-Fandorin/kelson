use axum::{
    extract::FromRequestParts,
    http::{StatusCode, header, request},
    response::{IntoResponse, Response},
};
use kelson_error::{Error, Kind};
use kelson_lifecycle::Handle;
use kelson_websocket::{Upgraded, WebSocket, WebSocketUpgrade};

use crate::{RequestContext, unavailable};

/// Extractor for a WebSocket on an HTTP/1.1 GET route wrapped by [`crate::Http`].
///
/// Authenticate the caller and check the browser origin with
/// [`allows_origin`](super::allows_origin) before calling [`Self::on_upgrade`]. Behind
/// [`Http::local_only`](crate::Http::local_only) you need that check only if every Origin must
/// match your list, because the gate can accept `Origin: null`.
///
/// The callback receives a [`WebSocket<Upgraded>`](WebSocket) and the lifecycle
/// handle. Use [`WebSocket::recv_text`] and [`WebSocket::send_text`] to exchange text
/// messages. Enable [`WebSocket::keep_alive_timeout`] to detect a silent client.
///
/// Without [`crate::Http`] the extractor returns 500. Otherwise it uses
/// [`WebSocketUpgrade`] to check the request. It rejects URLs with a query
/// (403), other HTTP versions (400), other methods (405 with `Allow: GET`)
/// and invalid upgrade headers (400). Missing server upgrade state gets 426.
///
/// ```
/// use std::{sync::Arc, time::Duration};
///
/// use kelson_http::{
///     Origin,
///     axum::{
///         extract::State,
///         http::{HeaderMap, StatusCode},
///         response::{IntoResponse, Response},
///     },
///     websocket::{Upgrade, allows_origin},
/// };
///
/// // An authentication layer checks the caller before this handler runs.
/// async fn echo(
///     State(allowed): State<Arc<[Origin]>>,
///     headers: HeaderMap,
///     upgrade: Upgrade,
/// ) -> Response {
///     if !allows_origin(&headers, &allowed) {
///         return StatusCode::FORBIDDEN.into_response();
///     }
///
///     upgrade.on_upgrade(|socket, lifecycle| async move {
///         let mut socket = socket.keep_alive_timeout(Duration::from_secs(300));
///         loop {
///             let message = tokio::select! {
///                 biased;
///                 () = lifecycle.closed() => break,
///                 message = socket.recv_text() => message,
///             };
///
///             let Ok(Some(text)) = message else { return };
///             if socket.send_text(text).await.is_err() {
///                 return;
///             }
///         }
///
///         let close = socket.close_with(1001, "server shutting down");
///         let _ = tokio::time::timeout(Duration::from_secs(1), close).await;
///     })
/// }
/// ```
///
/// The [`rpc_ping` example](https://github.com/Yon-Fandorin/kelson/blob/main/crates/http/examples/rpc_ping.rs)
/// runs an echo server on loopback.
#[derive(Debug)]
pub struct Upgrade {
    upgrade: WebSocketUpgrade,
    lifecycle: Handle,
}

impl Upgrade {
    /// Sets the message limit in both directions, 4 MiB by default.
    /// Incoming frames may carry up to the larger of this limit and 125
    /// bytes so that control frames still fit.
    #[must_use]
    pub fn max_message_size(mut self, limit: usize) -> Self {
        self.upgrade = self.upgrade.max_message_size(limit);

        self
    }

    /// Returns the 101 response and runs `serve` once the upgrade succeeds.
    ///
    /// Admits the connection just before returning the response, so upgrades
    /// still succeed during the shutdown delay. Once admission closes, this
    /// method returns 503 with `Retry-After` and never calls `serve`.
    ///
    /// Admission covers the pending upgrade and lasts until `serve` returns.
    /// Await the connection's work inside `serve` because shutdown does not
    /// track tasks spawned from it. When [`Handle::closed`] resolves, use
    /// [`WebSocket::close_with`] to send code 1001. Set a timeout for the reply.
    ///
    /// At the shutdown deadline, the lifecycle requests cancellation. The
    /// callback is dropped at its next poll. If it is still waiting for a
    /// send to finish, it may never send the close frame. A callback whose
    /// connection is cancelled before it starts is never called.
    ///
    /// # Panics
    ///
    /// Panics if admission succeeds outside a Tokio runtime.
    #[must_use = "Return this response from the handler to complete the upgrade."]
    pub fn on_upgrade<F, Fut>(self, serve: F) -> Response
    where
        F: FnOnce(WebSocket<Upgraded>, Handle) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let Some(permit) = self.lifecycle.try_admit() else {
            return unavailable::closed().into_response();
        };

        let lifecycle = self.lifecycle;

        self.upgrade.on_upgrade(move |socket| async move {
            tokio::select! {
                biased;
                () = permit.cancelled() => {}
                // Calling `serve` inside the future defers it to the
                // first poll, after the cancellation check.
                () = async move { serve(socket, lifecycle).await } => {}
            }
        })
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Upgrade {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        let context = RequestContext::from_request_parts(parts, state).await?;
        let upgrade = WebSocketUpgrade::from_request_parts(parts, state)
            .await
            .map_err(|status| match status {
                StatusCode::FORBIDDEN => Error::from_kind(Kind::PermissionDenied).into_response(),
                StatusCode::METHOD_NOT_ALLOWED => {
                    (status, [(header::ALLOW, "GET")]).into_response()
                },
                _ => status.into_response(),
            })?;

        Ok(Self {
            upgrade,
            lifecycle: context.lifecycle().clone(),
        })
    }
}
