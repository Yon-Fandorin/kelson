//! When a request may be sent more than once.

use std::time::{Duration, SystemTime};

use http::{HeaderMap, Method, header::RETRY_AFTER};

/// When a request may be sent more than once.
///
/// `GET`, `HEAD`, `OPTIONS`, `TRACE` and `QUERY` start with
/// [`EvenIfProcessed`](Self::EvenIfProcessed) and other methods with
/// [`IfNotProcessed`](Self::IfNotProcessed). A body that cannot be copied, such as a stream, is
/// sent once. To preserve these guarantees, enable redirects only through
/// [`follow_redirects`](crate::HttpClientBuilder::follow_redirects) and keep reqwest retries off.
///
/// A `connect_timeout` counts as a connection failure. If the overall request
/// [`timeout`](crate::RequestBuilder::timeout) expires, the client does not retry, even
/// while connecting. A read timeout or an error reading the body also ends the attempt
/// without a retry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Resend {
    /// Sends the request once. Use this for operations such as placing an order.
    ///
    /// A 401 from the request's original origin still marks a renewable token as rejected for
    /// the next request. If you change the transport through
    /// [`configure`](crate::HttpClientBuilder::configure) or
    /// [`reqwest`](crate::HttpClientBuilder::reqwest), keep redirects and retries disabled.
    Never,
    /// Retries connection failures before the request is sent. Also retries once with a new
    /// token after a 401 if the client uses a [`TokenSource`](crate::TokenSource).
    /// Neither retry applies once a server answers with a redirect that the client may follow.
    ///
    /// This assumes the server did not process the request. A second 401 leaves the new
    /// token in place and returns the response.
    IfNotProcessed,
    /// Also retries after 429, 502, 503 or 504, or a disconnect before the response.
    /// Connection failures still qualify after a redirect. A response with a different
    /// final URL prevents retries.
    /// The server may have processed the first request. See
    /// [`max_retries`](crate::HttpClientBuilder::max_retries) for the retry count and delays.
    EvenIfProcessed,
}

impl Resend {
    pub(crate) fn for_method(method: &Method) -> Self {
        if method.is_safe() {
            Self::EvenIfProcessed
        } else {
            Self::IfNotProcessed
        }
    }
}

/// Returns how long a response asks to wait in `Retry-After`.
///
/// Use it on a 429 or 503 that the client returned because the wait was too long or the retries
/// were used up. Returns `None` for missing, repeated or malformed values. Dates use the
/// system time. [`Attempt::wait`](crate::Attempt::wait) uses the client's clock instead.
#[must_use]
pub fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    retry_after_at(headers, SystemTime::now())
}

pub fn retry_after_at(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    let mut values = headers.get_all(RETRY_AFTER).iter();
    let text = values.next()?.to_str().ok()?.trim();
    if values.next().is_some() {
        return None;
    }

    // Delay seconds contain only digits. Integer parsing alone also accepts a leading plus.
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        return text.parse().ok().map(Duration::from_secs);
    }

    let date = httpdate::parse_http_date(text).ok()?;
    Some(date.duration_since(now).unwrap_or_default())
}
