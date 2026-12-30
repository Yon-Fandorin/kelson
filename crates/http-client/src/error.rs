//! What an application can tell apart when a request fails.

use std::{borrow::Cow, error::Error as StdError, fmt, iter, sync::Arc, time::Duration};

use http_body_util::LengthLimitError;
use kelson_error::{Args, Code, CodeInfo, CodedError, Kind, register_error};

use crate::{SseError, oauth2::endpoint::Refusal};

/// An error returned by a token store, a token issuer or a request callback.
pub type BoxError = Box<dyn StdError + Send + Sync>;

/// Failure to get a token, or to send a request and read its response.
///
/// A response with a 4xx or 5xx status is not an error until you call `error_for_status`.
/// Converting a reqwest error with `?` removes the user name, password, path, query and fragment
/// from its URL.
/// Avoid logging `Debug` output or the full chain of causes. They may include text from
/// the token server or your token store. A request callback's error is visible in the
/// chain of causes.
#[non_exhaustive]
pub enum Error {
    /// Invalid settings or a request URL prevented this attempt from being sent.
    Setup(String),
    /// Only the user can get the next token, by signing in. The cause says why.
    ///
    /// If the server described the reason, its text is the cause of the cause. To return this from
    /// a function that issues tokens, pass `Arc::new(error)`, or `BoxError::from("text").into()`.
    SignInRequired(Arc<dyn StdError + Send + Sync>),
    /// The user signed in or out before the request was sent, so it was not sent.
    ///
    /// The request belongs to the previous sign-in. If you send it again, it goes out as the
    /// current user.
    SignInChanged,
    /// The token could not be issued, renewed, read, saved or put in a header.
    ///
    /// Use `downcast_ref` on [`source`](std::error::Error::source) to find the original
    /// error from your [`TokenStore`](crate::TokenStore) or issuer.
    Token(Arc<dyn StdError + Send + Sync>),
    /// A [client function](crate::HttpClientBuilder::before_send) or a
    /// [request handler](crate::SendHandler::before_send) stopped this attempt.
    ///
    /// Use `downcast_ref` on the cause to recover the application's error. The client does
    /// not retry this failure.
    BeforeSend(BoxError),
    /// The request failed, or its response has an error status or could not be read.
    ///
    /// `is_connect`, `status`, `is_timeout` and `is_decode` of the cause tell these apart. Of the
    /// URL, the error keeps only the address of the server.
    Request(reqwest::Error),
    /// A stream of events cannot be read any further.
    Sse(SseError),
}

impl Error {
    /// Creates a token error that asks [`TokenSource`](crate::TokenSource) to wait before issuing
    /// again.
    ///
    /// Return this from a custom issuer to share the failure for at least `delay` or one second,
    /// whichever is longer. A delay beyond the clock's range falls back to one second.
    /// The cause determines whether the error is transient and remains available through
    /// [`source`](std::error::Error::source). If the cause requires a sign-in, the source
    /// reports [`Error::SignInRequired`] and ignores the delay.
    pub fn retry_token_after(delay: Duration, cause: impl Into<BoxError>) -> Self {
        let mut cause = cause.into();
        if let Some(error) = cause.downcast_mut::<reqwest::Error>() {
            redact_url(error);
        }
        Self::Token(Arc::new(TokenDelay { delay, cause }))
    }

    /// Returns whether the same request may succeed later without a change.
    ///
    /// This includes connection failures, timeouts, interrupted bodies and HTTP status codes
    /// 408, 425, 429 and 5xx. A malformed JSON response or a body over the size limit is
    /// permanent. OAuth 2.0 token endpoint refusals are transient on 429 and 5xx.
    ///
    /// The server may already have processed the request. Use [`Resend`](crate::Resend)
    /// to control automatic retries.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Setup(_)
            | Self::SignInRequired(_)
            | Self::SignInChanged
            | Self::BeforeSend(_)
            | Self::Sse(_) => false,
            Self::Token(cause) => causes(&**cause).any(|cause| {
                cause.downcast_ref().is_some_and(SourceError::is_transient)
                    || cause.downcast_ref().is_some_and(Refusal::is_transient)
                    || cause.downcast_ref().is_some_and(is_transient)
            }),
            Self::Request(error) => is_transient(error),
        }
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Setup(reason) => f.debug_tuple("Setup").field(reason).finish(),
            Self::SignInRequired(cause) => f.debug_tuple("SignInRequired").field(cause).finish(),
            Self::SignInChanged => f.write_str("SignInChanged"),
            Self::Token(cause) => f.debug_tuple("Token").field(cause).finish(),
            // The callback has access to the authenticated request.
            Self::BeforeSend(_) => f.debug_tuple("BeforeSend").finish_non_exhaustive(),
            Self::Request(error) => f.debug_tuple("Request").field(error).finish(),
            Self::Sse(error) => f.debug_tuple("Sse").field(error).finish(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Setup(reason) => reason,
            Self::SignInRequired(_) => "the user has to sign in",
            Self::SignInChanged => "the user signed in or out before the request was sent",
            Self::Token(_) => "cannot get a token",
            Self::BeforeSend(_) => "cannot prepare the request for sending",
            Self::Request(_) => "request failed",
            Self::Sse(_) => "cannot read the stream of events",
        })
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Setup(_) | Self::SignInChanged => None,
            // Unwrap the delay and the Arc so callers can downcast the original cause.
            Self::Token(cause) if let Some(delayed) = cause.downcast_ref::<TokenDelay>() => {
                Some(&*delayed.cause)
            },
            Self::SignInRequired(cause) | Self::Token(cause) => Some(&**cause),
            Self::BeforeSend(cause) => Some(&**cause),
            Self::Request(error) => Some(error),
            Self::Sse(error) => Some(error),
        }
    }
}

impl From<reqwest::Error> for Error {
    fn from(mut error: reqwest::Error) -> Self {
        redact_url(&mut error);
        Self::Request(error)
    }
}

fn redact_url(error: &mut reqwest::Error) {
    if let Some(url) = error.url_mut() {
        let _ = url.set_username("");
        let _ = url.set_password(None);
        url.set_path("");
        url.set_query(None);
        url.set_fragment(None);
    }
}

#[register_error]
impl CodedError for Error {
    fn code(&self) -> Code<'static> {
        self.kind().default_code()
    }

    fn kind(&self) -> Kind {
        if self.is_transient() {
            Kind::Unavailable
        } else {
            Kind::Internal
        }
    }

    fn args(&self) -> Args {
        Args::new()
    }

    fn public_message(&self) -> Option<Cow<'_, str>> {
        None
    }

    fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Token(cause) => token_delay(&**cause),
            _ => None,
        }
    }

    fn codes() -> &'static [CodeInfo] {
        // All codes are already listed by kelson-error.
        &[]
    }
}

#[derive(Debug, thiserror::Error)]
#[error("the token issuer requested a delay")]
struct TokenDelay {
    delay: Duration,
    #[source]
    cause: BoxError,
}

fn token_delay(error: &(dyn StdError + 'static)) -> Option<Duration> {
    causes(error).find_map(|cause| {
        if let Some(delayed) = cause.downcast_ref::<TokenDelay>() {
            return Some(delayed.delay);
        }
        cause.downcast_ref::<Refusal>()?.retry_after
    })
}

/// Failure that the requests waiting for one token share.
#[derive(Clone, Debug)]
pub enum Failure {
    SignInRequired(Arc<dyn StdError + Send + Sync>),
    Other(Arc<dyn StdError + Send + Sync>),
}

impl Failure {
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::SignInRequired(_) => None,
            Self::Other(cause) => token_delay(&**cause),
        }
    }

    // Returns the status of the token server, which is all that a log line says about it.
    pub fn status(&self) -> Option<u16> {
        let (Self::SignInRequired(cause) | Self::Other(cause)) = self;

        refusal(&**cause).map(|refusal| refusal.status.as_u16())
    }
}

impl From<BoxError> for Failure {
    fn from(error: BoxError) -> Self {
        let error = match error.downcast::<Error>() {
            Ok(error) => match *error {
                Error::SignInRequired(cause) => return Self::SignInRequired(cause),
                Error::Token(cause) => {
                    if let Some(delay) = cause.downcast_ref::<TokenDelay>()
                        && let Some(reason) = sign_in_required(&*delay.cause)
                    {
                        return Self::SignInRequired(Arc::clone(reason));
                    }
                    return Self::Other(cause);
                },
                other => other.into(),
            },
            Err(error) => match error.downcast::<reqwest::Error>() {
                // Keep only the server address in the error URL.
                Ok(error) => Error::from(*error).into(),
                Err(error) => error,
            },
        };

        if sign_in_required(&*error).is_some() {
            Self::SignInRequired(error.into())
        } else {
            Self::Other(error.into())
        }
    }
}

impl From<SourceError> for Failure {
    fn from(error: SourceError) -> Self {
        Self::Other(Arc::new(error))
    }
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::SignInRequired(cause) => Self::SignInRequired(cause),
            Failure::Other(cause) => Self::Token(cause),
        }
    }
}

/// Failures that arise in this crate, not in a server or a store.
#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("no answer within {} seconds", .0.as_secs())]
    TimedOut(Duration),
    #[error("the new token expired before it could be used")]
    Expired,
    #[error("the token has a character that a header cannot carry")]
    Unsendable,
    #[error("the saved token is not in the expected JSON form")]
    Unreadable,
}

impl SourceError {
    fn is_transient(&self) -> bool {
        matches!(self, Self::TimedOut(_) | Self::Expired)
    }
}

impl From<SourceError> for Error {
    fn from(error: SourceError) -> Self {
        Self::Token(Arc::new(error))
    }
}

fn causes<'a>(
    error: &'a (dyn StdError + 'static),
) -> impl Iterator<Item = &'a (dyn StdError + 'static)> {
    iter::successors(Some(error), |&error| error.source())
}

fn sign_in_required<'a>(
    error: &'a (dyn StdError + 'static),
) -> Option<&'a Arc<dyn StdError + Send + Sync>> {
    causes(error).find_map(|cause| match cause.downcast_ref() {
        Some(Error::SignInRequired(reason)) => Some(reason),
        _ => None,
    })
}

fn refusal<'a>(error: &'a (dyn StdError + 'static)) -> Option<&'a Refusal> {
    causes(error).find_map(|cause| cause.downcast_ref())
}

// A response that breaks off reads as a decoding error, like JSON of another shape and a body over
// the limit of the client.
fn is_transient(error: &reqwest::Error) -> bool {
    match error.status() {
        Some(status) => matches!(status.as_u16(), 408 | 425 | 429 | 500..=599),
        None => {
            let is_permanent =
                causes(error).any(|c| c.is::<serde_json::Error>() || c.is::<LengthLimitError>());
            let is_interrupted =
                error.is_request() || error.is_body() || error.is_timeout() || error.is_decode();

            is_interrupted && !is_permanent
        },
    }
}
