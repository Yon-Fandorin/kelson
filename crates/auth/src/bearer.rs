use std::{error::Error, fmt};

use http::{HeaderMap, header};
use subtle::ConstantTimeEq;

use crate::headers::single;

/// Invalid bearer credentials. The error holds no part of the header or the token.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidBearer;

impl fmt::Display for InvalidBearer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid bearer credentials")
    }
}

impl Error for InvalidBearer {}

/// Borrows the bearer token from a single `Authorization` header.
///
/// Returns `Ok(None)` if the header is absent or uses another scheme.
/// The scheme is case-insensitive. The token keeps its original case and padding.
/// To accept one token that you chose, use [`BearerToken`] instead of comparing the result.
///
/// # Errors
///
/// Returns [`InvalidBearer`] for repeated or unreadable headers, a missing scheme,
/// or bearer credentials that fail the [RFC 6750 syntax](https://www.rfc-editor.org/rfc/rfc6750#section-2.1).
///
/// # Example
///
/// ```
/// use kelson_auth::{bearer_token, http::{HeaderMap, HeaderValue, header}};
///
/// let mut headers = HeaderMap::new();
/// headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer aB.12"));
/// assert_eq!(bearer_token(&headers)?, Some("aB.12"));
/// # Ok::<(), kelson_auth::InvalidBearer>(())
/// ```
#[must_use = "Reject malformed credentials before trying another authentication method."]
pub fn bearer_token(headers: &HeaderMap) -> Result<Option<&str>, InvalidBearer> {
    if !headers.contains_key(header::AUTHORIZATION) {
        return Ok(None);
    }

    let value = single(headers, header::AUTHORIZATION).ok_or(InvalidBearer)?;
    let end = value.find([' ', '\t']).unwrap_or(value.len());
    let (scheme, token) = value.split_at(end);
    if scheme.is_empty() {
        return Err(InvalidBearer);
    }

    if !scheme.eq_ignore_ascii_case("Bearer") {
        return Ok(None);
    }

    let token = token.trim_start_matches(' ');
    if !is_b64token(token) {
        return Err(InvalidBearer);
    }

    Ok(Some(token))
}

/// The one bearer token that a service accepts.
///
/// No minimum length is enforced, so use a long random value.
/// `Debug` does not show the token.
///
/// # Example
///
/// ```
/// use kelson_auth::{BearerToken, http::{HeaderMap, HeaderValue, header}};
///
/// // Load the token from your settings. This one only shows the shape.
/// let token = BearerToken::new("aB.12")?;
/// let mut headers = HeaderMap::new();
/// assert!(!token.matches(&headers));
///
/// headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer aB.12"));
/// assert!(token.matches(&headers));
/// # Ok::<(), kelson_auth::InvalidBearer>(())
/// ```
#[derive(Clone)]
pub struct BearerToken(String);

impl BearerToken {
    /// Creates the token that requests have to carry.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidBearer`] if `token` fails the
    /// [RFC 6750 syntax](https://www.rfc-editor.org/rfc/rfc6750#section-2.1), because
    /// [`bearer_token`] could not read it from a request.
    pub fn new(token: impl Into<String>) -> Result<Self, InvalidBearer> {
        let token = token.into();
        if !is_b64token(&token) {
            return Err(InvalidBearer);
        }

        Ok(Self(token))
    }

    /// Returns whether the headers carry this token, as [`bearer_token`] reads it.
    ///
    /// Returns `false` if the `Authorization` header is absent, repeated or malformed,
    /// uses another scheme or carries another token.
    ///
    /// Tokens of the same length are compared in constant time with
    /// [`subtle`](https://docs.rs/subtle). A token of another length is refused without
    /// that comparison, so response times can reveal the length.
    #[must_use]
    pub fn matches(&self, headers: &HeaderMap) -> bool {
        let Ok(Some(token)) = bearer_token(headers) else {
            return false;
        };

        token.as_bytes().ct_eq(self.0.as_bytes()).into()
    }
}

impl fmt::Debug for BearerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BearerToken").finish_non_exhaustive()
    }
}

// The `b64token` rule of RFC 6750.
fn is_b64token(token: &str) -> bool {
    let unpadded = token.trim_end_matches('=');

    !unpadded.is_empty()
        && unpadded
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~+/".contains(&byte))
}
