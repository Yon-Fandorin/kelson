//! Checks a buffered axum Problem Details response.

use axum::response::Response;

use crate::Code;

/// Checks a buffered axum Problem Details response against a machine code.
/// Collect the response body into bytes first. Requires both `axum` and `testkit`.
///
/// # Panics
///
/// Panics if the response is not a client or server error, has the wrong
/// content type, code or detail shape, or includes a conflicting status.
pub fn assert_problem<'a>(response: &Response<impl AsRef<[u8]>>, code: impl Into<Code<'a>>) {
    let status = response.status();
    assert!(
        status.is_client_error() || status.is_server_error(),
        "expected a client or server error, got {status}"
    );
    assert_eq!(
        response.headers()["content-type"],
        "application/problem+json"
    );

    let bytes = response.body().as_ref();
    let Ok(body) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        panic!(
            "expected a JSON problem, got {:?}",
            String::from_utf8_lossy(bytes)
        );
    };

    assert_eq!(body["code"], code.into().as_str());
    assert!(
        body["detail"].is_string(),
        "expected a string problem detail in {body}"
    );
    if let Some(value) = body.get("status") {
        assert_eq!(value, status.as_u16());
    }
}
