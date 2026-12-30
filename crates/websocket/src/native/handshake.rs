use kelson_auth::Origin;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::{
    accept_hdr_async_with_config, client_async_with_config,
    tungstenite::{
        client::IntoClientRequest,
        handshake::server::{Callback, ErrorResponse, Request, Response},
        http::StatusCode,
        protocol::Role,
    },
};

use super::{config::config, connection::Connection, failure::sanitize, stream::QueuedStream};
use crate::WebSocketError;

pub async fn accept<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    allowed_origins: &[Origin],
    limit: usize,
) -> Result<Connection<S>, WebSocketError> {
    let socket = accept_hdr_async_with_config(
        QueuedStream::new(stream, Role::Server),
        Origins(allowed_origins),
        Some(config(limit)),
    )
    .await
    .map_err(sanitize)?;

    Ok(Connection::new(socket, limit))
}

struct Origins<'a>(&'a [Origin]);

impl Callback for Origins<'_> {
    fn on_request(self, request: &Request, response: Response) -> Result<Response, ErrorResponse> {
        let allowed = kelson_auth::allows_origin(request.headers(), self.0);
        if !allowed || request.uri().query().is_some() {
            let mut denied = ErrorResponse::new(None);
            *denied.status_mut() = StatusCode::FORBIDDEN;
            return Err(denied);
        }

        Ok(response)
    }
}

pub async fn connect<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    request: impl IntoClientRequest,
    limit: usize,
) -> Result<Connection<S>, WebSocketError> {
    let (socket, _) = client_async_with_config(
        request.into_client_request().map_err(sanitize)?,
        QueuedStream::new(stream, Role::Client),
        Some(config(limit)),
    )
    .await
    .map_err(sanitize)?;

    Ok(Connection::new(socket, limit))
}
