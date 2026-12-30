//! Checks HTTP upgrade requests and hands accepted connections to the application.

use axum::{
    body::Body,
    extract::FromRequestParts,
    http::{HeaderMap, Method, Request, StatusCode, Version, header, request::Parts},
    response::Response,
};
use hyper::upgrade::OnUpgrade;
use tokio_tungstenite::tungstenite::handshake::server::create_response;

use super::{
    super::socket::WebSocket,
    upgraded::{Upgraded, from_upgrade},
};
use crate::{MAX_MESSAGE_SIZE, message};

/// An axum extractor for a WebSocket on an HTTP/1.1 route.
///
/// Authenticate the caller and check the Origin with [`crate::allows_origin`]
/// before calling [`Self::on_upgrade`]. The extractor refuses these requests:
///
/// - 403 for a URL with a query, where a token would end up in logs.
/// - 400 for an HTTP version other than 1.1, a `Connection` header without the `Upgrade` token, or
///   an `Upgrade`, `Sec-WebSocket-Version` or `Sec-WebSocket-Key` header that is missing, repeated
///   or invalid.
/// - 405 for a method other than GET.
/// - 426 if the server attached no upgrade to the request.
///
/// `axum::serve` supports upgrades but leaves `TCP_NODELAY` off. Set it on each
/// accepted connection, for example with axum's
/// [`ListenerExt::tap_io`](axum::serve::ListenerExt::tap_io), or a small message
/// can wait tens of milliseconds until the client acknowledges the one before
/// it. If you drive hyper yourself, serve the connection with upgrades enabled.
///
/// The application decides which connections to admit and when to close
/// them. Use `kelson-http` for admission and shutdown tracking, or axum's
/// `ws` feature to handle binary messages and control frames directly.
///
/// ```
/// use std::{sync::Arc, time::Duration};
///
/// use kelson_websocket::{
///     MAX_MESSAGE_SIZE, Origin, Upgraded, WebSocket, WebSocketUpgrade, allows_origin,
///     axum::{
///         Router, extract::State, http::{HeaderMap, StatusCode},
///         response::{IntoResponse, Response}, routing::get,
///     },
/// };
///
/// fn routes(origins: Arc<[Origin]>) -> Router {
///     Router::new().route("/rpc", get(socket)).with_state(origins)
/// }
///
/// // An authentication layer checks the caller before this handler runs.
/// async fn socket(
///     State(origins): State<Arc<[Origin]>>,
///     headers: HeaderMap,
///     upgrade: WebSocketUpgrade,
/// ) -> Response {
///     if !allows_origin(&headers, &origins) {
///         return StatusCode::FORBIDDEN.into_response();
///     }
///
///     upgrade.max_message_size(MAX_MESSAGE_SIZE).on_upgrade(echo)
/// }
///
/// async fn echo(socket: WebSocket<Upgraded>) {
///     let mut socket = socket.keep_alive_timeout(Duration::from_secs(30));
///     while let Ok(Some(message)) = socket.recv_text().await {
///         if socket.send_text(message).await.is_err() {
///             break;
///         }
///     }
/// }
/// ```
#[derive(Debug)]
pub struct WebSocketUpgrade {
    pending: OnUpgrade,
    response: Response<()>,
    limit: usize,
}

impl<S: Send + Sync> FromRequestParts<S> for WebSocketUpgrade {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, StatusCode> {
        if parts.uri.query().is_some() {
            return Err(StatusCode::FORBIDDEN);
        }

        if parts.version != Version::HTTP_11 {
            return Err(StatusCode::BAD_REQUEST);
        }

        if parts.method != Method::GET {
            return Err(StatusCode::METHOD_NOT_ALLOWED);
        }

        let response = handshake_response(&parts.headers)?;
        let pending = parts
            .extensions
            .remove::<OnUpgrade>()
            .ok_or(StatusCode::UPGRADE_REQUIRED)?;

        Ok(Self {
            pending,
            response,
            limit: MAX_MESSAGE_SIZE,
        })
    }
}

impl WebSocketUpgrade {
    /// Sets the message limit in both directions, 4 MiB by default.
    /// Incoming frames may carry up to the larger of this limit and 125
    /// bytes so that control frames still fit.
    #[must_use]
    pub fn max_message_size(mut self, bytes: usize) -> Self {
        self.limit = message::limit(bytes);

        self
    }

    /// Returns the 101 response and runs `serve` in a separate Tokio task
    /// once the upgrade succeeds. If the upgrade fails, for example because the
    /// handler returns another response, the task drops `serve` without calling it.
    ///
    /// To wait for connections at shutdown, track them in the application.
    /// Acquire a permit before calling this method and move it into `serve`
    /// so it covers both the pending upgrade and the callback.
    ///
    /// # Panics
    ///
    /// Panics if called outside a Tokio runtime.
    #[must_use]
    pub fn on_upgrade<F, Fut>(self, serve: F) -> Response
    where
        F: FnOnce(WebSocket<Upgraded>) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        tokio::spawn(async move {
            let Ok(io) = self.pending.await else {
                return;
            };

            let socket = from_upgrade(io, self.limit).await;
            serve(socket).await;
        });

        self.response.map(|()| Body::empty())
    }
}

fn handshake_response(headers: &HeaderMap) -> Result<Response<()>, StatusCode> {
    let mut tokens = headers
        .get_all(header::CONNECTION)
        .iter()
        .flat_map(|value| value.as_bytes().split(|&b| b == b','));
    if !tokens.any(|token| token.trim_ascii().eq_ignore_ascii_case(b"upgrade")) {
        return Err(StatusCode::BAD_REQUEST);
    }

    // Tungstenite reads only the first Connection field. Give it the token
    // we found and one copy of each field it needs to validate the handshake.
    let mut request = Request::get("/").header(header::CONNECTION, "Upgrade");
    for name in [
        header::UPGRADE,
        header::SEC_WEBSOCKET_VERSION,
        header::SEC_WEBSOCKET_KEY,
    ] {
        let mut values = headers.get_all(&name).iter();
        let value = values.next().ok_or(StatusCode::BAD_REQUEST)?;
        if values.next().is_some() {
            return Err(StatusCode::BAD_REQUEST);
        }

        request = request.header(name, value);
    }

    let request = request.body(()).map_err(|_| StatusCode::BAD_REQUEST)?;

    create_response(&request).map_err(|_| StatusCode::BAD_REQUEST)
}
