//! A request that carries the credential of its client.

mod answer;
mod send;

use std::{fmt, time::Duration};

use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use reqwest::{Body, Request, Response};
use serde::Serialize;

use crate::{BoxError, Error, HttpClient, RateLimit, Resend};

/// Request to the API of an [`HttpClient`].
#[must_use = "call `send`, `send_with` or `send_with_handler` to send the request"]
pub struct RequestBuilder {
    client: HttpClient,
    request: reqwest::RequestBuilder,
    resend: Option<Resend>,
    rate_limits: Vec<RateLimit>,
}

impl RequestBuilder {
    pub(crate) fn new(client: HttpClient, request: reqwest::RequestBuilder) -> Self {
        Self {
            client,
            request,
            resend: None,
            rate_limits: Vec::new(),
        }
    }

    /// Adds a header.
    ///
    /// The credential of the client replaces a header of the same name.
    pub fn header<K, V>(self, name: K, value: V) -> Self
    where
        HeaderName: TryFrom<K>,
        <HeaderName as TryFrom<K>>::Error: Into<http::Error>,
        HeaderValue: TryFrom<V>,
        <HeaderValue as TryFrom<V>>::Error: Into<http::Error>,
    {
        self.with(|request| request.header(name, value))
    }

    /// Adds parameters to the query of the URL.
    pub fn query<T: Serialize + ?Sized>(self, query: &T) -> Self {
        self.with(|request| request.query(query))
    }

    /// Sets a JSON body.
    pub fn json<T: Serialize + ?Sized>(self, json: &T) -> Self {
        self.with(|request| request.json(json))
    }

    /// Sets a form body.
    pub fn form<T: Serialize + ?Sized>(self, form: &T) -> Self {
        self.with(|request| request.form(form))
    }

    /// Sets the body.
    pub fn body(self, body: impl Into<Body>) -> Self {
        self.with(|request| request.body(body))
    }

    /// Limits each attempt, from connecting to the end of the response body.
    ///
    /// It does not raise the limit of 30 seconds for the next part of an answer, which
    /// [`configure`](crate::HttpClientBuilder::configure) changes with `read_timeout`. Waiting for
    /// a token, for a rate limit or between attempts does not count. To cover those waits as well,
    /// wrap [`send`](Self::send) and any subsequent body reads in `tokio::time::timeout`.
    pub fn timeout(self, timeout: Duration) -> Self {
        self.with(|request| request.timeout(timeout))
    }

    /// Sets when this request is sent again.
    pub fn resend(mut self, resend: Resend) -> Self {
        self.resend = Some(resend);
        self
    }

    /// Adds a limit that this request keeps besides those of the client.
    ///
    /// Give the same limit to all requests that count together.
    pub fn rate_limit(mut self, limit: &RateLimit) -> Self {
        self.rate_limits.push(limit.clone());
        self
    }

    /// Changes the request with any other method of [`reqwest::RequestBuilder`].
    pub fn with(
        mut self,
        change: impl FnOnce(reqwest::RequestBuilder) -> reqwest::RequestBuilder,
    ) -> Self {
        self.request = change(self.request);
        self
    }

    /// Sends the request and returns the last response, whatever its status.
    ///
    /// Check the status or call `error_for_status()` to handle 4xx and 5xx responses. Read
    /// [`retry_after`](crate::retry_after) from the headers first if you need the delay.
    ///
    /// Dropping the future stops the request. A token renewal that it started goes on as long as
    /// the Tokio runtime runs, so a refresh token that works once is not lost.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SignInRequired`] or [`Error::Token`] if there is no token,
    /// [`Error::Setup`] if the URL belongs to another origin, and [`Error::Request`] if building
    /// or sending the request fails or the client cannot read the body for status detection.
    /// If the user signs in or out before the first attempt, the request fails with
    /// [`Error::SignInChanged`]. A change before a retry leaves the previous result in place.
    /// A [`before_send`](crate::HttpClientBuilder::before_send) function can stop any attempt
    /// with [`Error::BeforeSend`] or, if it changes the origin, [`Error::Setup`].
    ///
    /// # Panics
    ///
    /// Sending requires a Tokio runtime with I/O and time enabled. A panic in the token issuer,
    /// a `before_send` function or the status callback propagates to the caller.
    pub async fn send(self) -> Result<Response, Error> {
        send::send(self, None::<&mut dyn SendHandler>).await
    }

    /// Lets `decide` choose the delay after each transport failure or 4xx or 5xx response.
    ///
    /// Return `None` to stop or `Some(delay)` to retry, even if the server may have processed
    /// the request. Your decision overrides the retry count, total wait and `Retry-After`.
    /// Set a stopping condition. Returning [`Attempt::wait`] follows the policy of
    /// [`send`](Self::send).
    ///
    /// The client calls `decide` but ignores the delay for [`Resend::Never`], a body that
    /// cannot be copied or a response with a different final URL. If a server answered the
    /// attempt with a redirect, only [`Resend::EvenIfProcessed`] allows a retry, even on
    /// connection failure.
    /// The first 401 from the request's original origin still rejects a renewable token.
    /// Further attempts keep the replacement token.
    ///
    /// If the server answers with a 4xx or 5xx status, the client reads the body for up to five
    /// seconds before this decision, including for event streams. This limit does not apply to
    /// a successful answer that
    /// [`status_from_body`](crate::HttpClientBuilder::status_from_body) turns into an error.
    ///
    /// You can still read the response from the start if you stop. Take the status and
    /// `Retry-After` first, because reading the body reports an interrupted connection as an
    /// error. If the five seconds elapse, read the body promptly because `read_timeout` keeps
    /// running.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`send`](Self::send).
    ///
    /// # Panics
    ///
    /// Panics in the same cases as [`send`](Self::send) or if `decide` panics.
    pub async fn send_with(
        self,
        decide: impl FnMut(&Attempt<'_>) -> Option<Duration> + Send,
    ) -> Result<Response, Error> {
        let handler: &mut dyn SendHandler = &mut RetryDecision(decide);
        self.send_with_handler(handler).await
    }

    /// Sends this request with one [handler](SendHandler) for all its attempts.
    ///
    /// The handler can borrow local state. Dropping the future leaves that state available
    /// to the caller, including any responses recorded before a body read stalled.
    /// The client previews error bodies as in [`send_with`](Self::send_with), even with the
    /// default [`SendHandler::retry`].
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`send`](Self::send). The handler can also stop an attempt
    /// with [`Error::BeforeSend`] or cause [`Error::Setup`] by changing the origin.
    ///
    /// # Panics
    ///
    /// Panics in the same cases as [`send`](Self::send) or if a handler method panics.
    pub async fn send_with_handler(
        self,
        handler: &mut (impl SendHandler + ?Sized),
    ) -> Result<Response, Error> {
        send::send(self, Some(handler)).await
    }
}

impl fmt::Debug for RequestBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestBuilder").finish_non_exhaustive()
    }
}

/// Synchronous callbacks for the attempts of one [request](RequestBuilder::send_with_handler).
///
/// Attempt numbers start at one. The default methods leave the request unchanged and
/// follow the retry policy of [`RequestBuilder::send`].
#[expect(
    unused_variables,
    reason = "the default methods ignore their arguments, whose names appear in the docs"
)]
pub trait SendHandler: Send {
    /// Runs once just before sending attempt `number`.
    ///
    /// The client first applies credentials and rate limits, saves a copy if retries are
    /// possible and runs its [`before_send`](crate::HttpClientBuilder::before_send) functions.
    /// A signature they added does not cover your changes. Changes apply only to this
    /// attempt. Replacing the body with a stream prevents retries.
    ///
    /// Do not log the request. It can contain authentication headers and other secrets.
    /// Keep secrets out of returned errors because callers can inspect the original cause.
    ///
    /// # Errors
    ///
    /// Return an error to stop with [`Error::BeforeSend`]. Changing the scheme, host or port
    /// stops the attempt with [`Error::Setup`]. In either case the client sends nothing for
    /// this attempt and skips [`retry`](Self::retry).
    fn before_send(&mut self, number: usize, request: &mut Request) -> Result<(), BoxError> {
        Ok(())
    }

    /// Runs when the response headers arrive, before the client reads the body.
    ///
    /// This includes successes and 3xx responses the client does not follow. After redirects
    /// the client calls this method only for the final response. A transport failure without
    /// a response goes straight to [`retry`](Self::retry). Avoid logging the response
    /// because its URL and headers can contain secrets.
    ///
    /// `response.status()` is the server's status. [`Attempt::status`] reflects any subsequent
    /// change by [`status_from_body`](crate::HttpClientBuilder::status_from_body).
    fn on_response(&mut self, number: usize, response: &Response) {}

    /// Chooses the delay after a transport failure or a 4xx or 5xx response.
    ///
    /// The default returns [`Attempt::wait`]. Return `None` to stop or `Some(delay)` to override
    /// the retry limits. The same restrictions as for [`RequestBuilder::send_with`] apply.
    fn retry(&mut self, attempt: &Attempt<'_>) -> Option<Duration> {
        attempt.wait()
    }
}

struct RetryDecision<F>(F);

impl<F: FnMut(&Attempt<'_>) -> Option<Duration> + Send> SendHandler for RetryDecision<F> {
    fn retry(&mut self, attempt: &Attempt<'_>) -> Option<Duration> {
        (self.0)(attempt)
    }
}

/// A failed attempt observed by [`RequestBuilder::send_with`] or [`SendHandler::retry`].
pub struct Attempt<'a> {
    number: usize,
    result: &'a Result<Response, Error>,
    body: Option<&'a [u8]>,
    wait: Option<Duration>,
    waited: Duration,
}

impl Attempt<'_> {
    /// Returns the attempt number, starting at one.
    #[must_use]
    pub fn number(&self) -> usize {
        self.number
    }

    /// Returns the response status after any
    /// [`status_from_body`](crate::HttpClientBuilder::status_from_body) adjustment.
    #[must_use]
    pub fn status(&self) -> Option<StatusCode> {
        self.result.as_ref().ok().map(Response::status)
    }

    /// Returns the headers if the client received a response.
    #[must_use]
    pub fn headers(&self) -> Option<&HeaderMap> {
        self.result.as_ref().ok().map(Response::headers)
    }

    /// Returns the complete body, including an empty slice for an empty response.
    ///
    /// Returns `None` without a response, on a read failure or timeout, or above 64 KiB.
    #[must_use]
    pub fn body(&self) -> Option<&[u8]> {
        self.body
    }

    /// Returns the transport error with only the server address left in its URL.
    #[must_use]
    pub fn error(&self) -> Option<&Error> {
        self.result.as_ref().err()
    }

    /// Returns the delay [`RequestBuilder::send`] would use, or `None` to stop.
    ///
    /// The client uses its own clock to interpret dates in `Retry-After`.
    #[must_use]
    pub fn wait(&self) -> Option<Duration> {
        self.wait
    }

    /// Returns the sum of previous retry delays, excluding waits for tokens and rate limits.
    #[must_use]
    pub fn waited(&self) -> Duration {
        self.waited
    }
}

impl fmt::Debug for Attempt<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Attempt")
            .field("number", &self.number)
            .field("status", &self.status())
            .field("wait", &self.wait)
            .field("waited", &self.waited)
            .finish_non_exhaustive()
    }
}
