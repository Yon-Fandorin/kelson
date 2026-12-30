//! Keeps only the status and a delay in seconds from a refused upgrade.

use std::time::Duration;

use tokio_tungstenite::tungstenite::{handshake::client::Response, http::header};

use crate::WebSocketError;

pub fn refusal(response: &Response) -> WebSocketError {
    let status = response.status().as_u16();
    let retry_after = match status {
        429 | 503 => delay(response),
        _ => None,
    };

    WebSocketError::Refused {
        status,
        retry_after,
    }
}

fn delay(response: &Response) -> Option<Duration> {
    let mut values = response.headers().get_all(header::RETRY_AFTER).iter();
    let seconds = values.next()?.to_str().ok()?;
    if values.next().is_some() || !seconds.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    seconds.parse().ok().map(Duration::from_secs)
}
