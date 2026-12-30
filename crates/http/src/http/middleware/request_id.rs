//! Checks the incoming request ID before the middleware reuses it.

use axum::http::{HeaderMap, HeaderValue};

pub const REQUEST_ID_HEADER: &str = "x-request-id";

const MAX_REQUEST_ID_BYTES: usize = 128;

pub fn request_id(headers: &HeaderMap) -> Option<HeaderValue> {
    let mut ids = headers.get_all(REQUEST_ID_HEADER).iter();
    let id = ids.next()?;
    let bytes = id.as_bytes();
    if ids.next().is_some()
        || !(1..=MAX_REQUEST_ID_BYTES).contains(&bytes.len())
        || !bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(b))
    {
        return None;
    }

    Some(id.clone())
}
