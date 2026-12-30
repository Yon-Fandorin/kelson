//! Validates a WebSocket close request and waits for the driver's reply.

use tokio::sync::{mpsc, oneshot};

use super::Link;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use crate::websocket::tungstenite::protocol::frame::coding::CloseCode;
use crate::{ConnectionError, websocket::WebSocketError};

// The close code, reason and handshake result travel separately from the bounded send queue.
pub type Close = (u16, String, oneshot::Sender<Result<(), ConnectionError>>);

pub async fn request(
    link: &Link,
    requests: Option<&mpsc::Sender<Close>>,
    code: u16,
    reason: &str,
) -> Result<(), ConnectionError> {
    const MAX_REASON_BYTES: usize = 123;

    let Some(requests) = requests else {
        return Err(ConnectionError::Unsupported);
    };

    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    let allowed = CloseCode::from(code).is_allowed();
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    let allowed = matches!(code, 1000 | 3000..=4999);
    if !allowed {
        return Err(WebSocketError::InvalidCloseCode(code).into());
    }

    // Wake pending calls now, even if the driver is blocked writing a message. Record the
    // close before the request, so that a subscription dropped meanwhile leaves the driver
    // running.
    if !link.shared.close(ConnectionError::Closed) {
        return Err(link.failure());
    }

    let reason = &reason[..reason.floor_char_boundary(MAX_REASON_BYTES)];
    let (done, result) = oneshot::channel();
    // Only this call sends a request.
    requests
        .try_send((code, reason.to_owned(), done))
        .map_err(|_| link.failure())?;

    result.await.map_err(|_| link.failure())?
}
