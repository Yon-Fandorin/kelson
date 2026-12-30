//! A client for one API.

use std::{cell::Cell, fmt, sync::Arc, time::Duration};

use http::{HeaderMap, HeaderValue, Method, StatusCode};
use kelson_time::SystemClock;
use reqwest::{ClientBuilder, Request, Response, Url, redirect::Policy, retry};
#[cfg(all(feature = "rustls", not(feature = "tls")))]
use rustls::crypto::CryptoProvider;

use crate::{
    Auth, BoxError, Clock, Error, RateLimit, RequestBuilder, Resend, SecretString,
    auth::{Credential, header_name, secret_value},
};

const MAX_RETRIES: usize = 2;

pub const ERROR_BODY_TIMEOUT: Duration = Duration::from_secs(5);

/// HTTP client for one API that authenticates every request.
///
/// Clones share the connections, the token, the rate limits and the settings.
///
/// By default, the client allows 10 seconds to connect and 30 seconds for each read, including
/// the first. It returns redirects without following them. Check for 3xx explicitly because
/// `error_for_status` accepts them.
#[derive(Clone)]
pub struct HttpClient {
    pub(crate) shared: Arc<Shared>,
}

pub struct Shared {
    http: reqwest::Client,
    // Address of the API, without a slash at the end.
    base: String,
    pub origin: Url,
    pub credential: Credential,
    pub headers: HeaderMap,
    pub before_send: Vec<BeforeSend>,
    pub resend: Option<Resend>,
    pub max_retries: usize,
    pub max_retry_wait: Duration,
    pub rate_limits: Vec<RateLimit>,
    pub max_response_bytes: Option<usize>,
    pub status_from_body: Option<StatusFromBody>,
    pub clock: Arc<dyn Clock>,
}

type BeforeSend = Box<dyn Fn(&mut Request) -> Result<(), BoxError> + Send + Sync>;
pub type StatusFromBody = Box<dyn Fn(StatusCode, &HeaderMap, &[u8]) -> StatusCode + Send + Sync>;

tokio::task_local! {
    // A redirect proves that the request reached a server, even if the policy stops there.
    static REDIRECTED: Cell<bool>;
}

impl Shared {
    /// Returns the result and whether the server answered with a redirect that the policy judged.
    pub async fn execute(&self, request: Request) -> (reqwest::Result<Response>, bool) {
        let sending = async {
            let result = self.http.execute(request).await;
            (result, REDIRECTED.with(Cell::get))
        };

        REDIRECTED.scope(Cell::new(false), sending).await
    }
}

impl HttpClient {
    /// Creates a client for the API at `base` with the default settings.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Setup`] if `base` is not an `http` or `https` URL, if it has a user, a
    /// query or a fragment, if it is an `https` URL and the crate was built without a TLS feature,
    /// or if a header cannot carry the name or value in `auth`. With only the `rustls` feature,
    /// a missing default crypto provider also returns [`Error::Setup`]. Returns [`Error::Request`]
    /// if reqwest cannot create the client.
    ///
    /// # Panics
    ///
    /// With both TLS features off, another dependency can still enable
    /// `reqwest/rustls-no-provider`. If reqwest has no crypto provider and the process has
    /// no default provider, reqwest panics even for an `http` URL.
    pub fn new(base: impl Into<String>, auth: impl Into<Auth>) -> Result<Self, Error> {
        Self::builder(base, auth).build()
    }

    /// Starts a client whose settings you can change.
    pub fn builder(base: impl Into<String>, auth: impl Into<Auth>) -> HttpClientBuilder {
        HttpClientBuilder {
            base: base.into(),
            auth: auth.into(),
            headers: Vec::new(),
            before_send: Vec::new(),
            http: None,
            configure: Vec::new(),
            redirects: None,
            resend: None,
            max_retries: MAX_RETRIES,
            max_retry_wait: Duration::from_secs(30),
            rate_limits: Vec::new(),
            max_response_bytes: None,
            status_from_body: None,
            clock: None,
        }
    }

    /// Starts a request to `path`, which is appended to the address of the API.
    ///
    /// With the address `https://api.example.com/v1`, both `/orders` and `orders` mean
    /// `https://api.example.com/v1/orders`. A full URL, such as a link to the next page, has to
    /// have the scheme, host and port of the API. Otherwise [`RequestBuilder::send`] fails with
    /// [`Error::Setup`] and sends nothing.
    pub fn request(&self, method: Method, path: impl AsRef<str>) -> RequestBuilder {
        let path = path.as_ref();
        let url = match Url::parse(path) {
            Ok(url) if url.has_host() => url.into(),
            _ => format!("{}/{}", self.shared.base, path.trim_start_matches('/')),
        };

        RequestBuilder::new(self.clone(), self.shared.http.request(method, url))
    }

    /// Starts a `GET` request. See [`request`](Self::request) for `path`.
    pub fn get(&self, path: impl AsRef<str>) -> RequestBuilder {
        self.request(Method::GET, path)
    }

    /// Starts a `POST` request. See [`request`](Self::request) for `path`.
    pub fn post(&self, path: impl AsRef<str>) -> RequestBuilder {
        self.request(Method::POST, path)
    }

    /// Starts a `PUT` request. See [`request`](Self::request) for `path`.
    pub fn put(&self, path: impl AsRef<str>) -> RequestBuilder {
        self.request(Method::PUT, path)
    }

    /// Starts a `PATCH` request. See [`request`](Self::request) for `path`.
    pub fn patch(&self, path: impl AsRef<str>) -> RequestBuilder {
        self.request(Method::PATCH, path)
    }

    /// Starts a `DELETE` request. See [`request`](Self::request) for `path`.
    pub fn delete(&self, path: impl AsRef<str>) -> RequestBuilder {
        self.request(Method::DELETE, path)
    }
}

impl fmt::Debug for HttpClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpClient")
            .field("origin", &self.shared.origin.origin().ascii_serialization())
            .finish_non_exhaustive()
    }
}

type Configure = Box<dyn FnOnce(ClientBuilder) -> ClientBuilder + Send>;

/// Settings of an [`HttpClient`].
#[must_use = "a builder does nothing until it is built"]
pub struct HttpClientBuilder {
    base: String,
    auth: Auth,
    // The last field tells whether the value is secret.
    headers: Vec<(String, String, bool)>,
    before_send: Vec<BeforeSend>,
    http: Option<reqwest::Client>,
    configure: Vec<Configure>,
    redirects: Option<Policy>,
    resend: Option<Resend>,
    max_retries: usize,
    max_retry_wait: Duration,
    rate_limits: Vec<RateLimit>,
    max_response_bytes: Option<usize>,
    status_from_body: Option<StatusFromBody>,
    clock: Option<Arc<dyn Clock>>,
}

impl HttpClientBuilder {
    /// Adds a header such as `user-agent` or an API version to every request.
    ///
    /// The same header on a request replaces it.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into(), false));
        self
    }

    /// Adds a second secret, such as the key of an application next to the token of a user.
    ///
    /// It is hidden in `Debug` output.
    pub fn secret_header(mut self, name: impl Into<String>, value: SecretString) -> Self {
        let value = value.expose_secret().to_owned();
        self.headers.push((name.into(), value, true));
        self
    }

    /// Changes each request just before it is sent, for example to sign it.
    ///
    /// Functions run synchronously in registration order after the client adds the headers
    /// and token and counts the attempt against all rate limits. Each retry, including one
    /// after a 401, starts from a copy made before these changes. Use a
    /// [`TokenSource`](crate::TokenSource) to fetch credentials asynchronously. These functions
    /// do not run on [`OAuth2`](crate::OAuth2) token requests.
    ///
    /// You can change the path or query. Changing the scheme, host or port stops the attempt
    /// with [`Error::Setup`]. Returning an error stops it with [`Error::BeforeSend`]. Both
    /// outcomes consume the rate limit slot without sending the request.
    /// The default retry policy depends on the original HTTP method, even if you change it.
    ///
    /// The function cannot see headers the transport adds later, including `Host`,
    /// `User-Agent`, `Accept` and `default_headers` set through [`configure`](Self::configure).
    /// To sign any of these headers, set them explicitly with [`header`](Self::header).
    ///
    /// This example signs a request without a body, such as a GET, with an empty slice.
    /// It rejects streaming bodies.
    ///
    /// ```
    /// use kelson_http_client::{
    ///     BoxError, HttpClientBuilder,
    ///     reqwest::{Request, header::HeaderValue},
    /// };
    ///
    /// fn signed(
    ///     client: HttpClientBuilder,
    ///     sign: fn(&Request, &[u8]) -> Result<HeaderValue, BoxError>,
    /// ) -> HttpClientBuilder {
    ///     client.before_send(move |request| {
    ///         let bytes: &[u8] = match request.body() {
    ///             None => &[],
    ///             Some(body) => body.as_bytes().ok_or("cannot sign a streaming body")?,
    ///         };
    ///         let mut signature = sign(request, bytes)?;
    ///         signature.set_sensitive(true);
    ///         request.headers_mut().insert("x-signature", signature);
    ///         Ok(())
    ///     })
    /// }
    /// ```
    pub fn before_send(
        mut self,
        change: impl Fn(&mut Request) -> Result<(), BoxError> + Send + Sync + 'static,
    ) -> Self {
        self.before_send.push(Box::new(change));
        self
    }

    /// Changes the settings of the connections, for example the time limit or a proxy.
    ///
    /// The function receives a builder that has the defaults of this crate, and its changes win.
    /// Later calls add to earlier ones.
    ///
    /// Use [`follow_redirects`](Self::follow_redirects) for redirects. Enabling redirects or
    /// retries directly in reqwest can bypass [`Resend`] and repeat an operation the server
    /// already processed.
    pub fn configure(
        mut self,
        change: impl FnOnce(ClientBuilder) -> ClientBuilder + Send + 'static,
    ) -> Self {
        self.configure.push(Box::new(change));
        self
    }

    /// Follows redirects according to `policy`, applied after [`configure`](Self::configure).
    ///
    /// By default the client disables redirects and `Referer`. When the host changes, reqwest
    /// removes `Authorization` but can forward secrets in other headers.
    ///
    /// Once a server answers an attempt with a redirect, only [`Resend::EvenIfProcessed`]
    /// permits a retry, even if the next connection fails, the redirect leads back to the
    /// original URL or `policy` refuses it. A response with a different final URL (ignoring
    /// fragments) always prevents retries.
    pub fn follow_redirects(mut self, policy: Policy) -> Self {
        self.redirects = Some(policy);
        self
    }

    /// Sends requests with a client that already exists, to share its connections.
    ///
    /// The supplied client keeps its own transport settings. Build it with
    /// `.redirect(Policy::none()).retry(retry::never())` to keep [`Resend`] in control.
    /// Otherwise an operation the server already processed could run twice.
    /// It can provide HTTPS even when this crate has no TLS feature enabled.
    pub fn reqwest(mut self, client: reqwest::Client) -> Self {
        self.http = Some(client);
        self
    }

    /// Sets when requests are sent again, instead of choosing by method.
    pub fn resend(mut self, resend: Resend) -> Self {
        self.resend = Some(resend);
        self
    }

    /// Sets the number of automatic retries. The default is 2.
    ///
    /// The single retry after a 401 is separate and remains available even at zero.
    ///
    /// The wait is what the server asks for in `Retry-After`, or else half a second and then twice
    /// as long each time, with a random addition. An unreadable header stops automatic retries.
    pub fn max_retries(mut self, max_retries: usize) -> Self {
        self.max_retries = max_retries;
        self
    }

    /// Limits the sum of automatic retry delays for one request. The default is 30 seconds.
    ///
    /// If the next delay would exceed the limit, the client returns the last result immediately.
    /// Time spent waiting for tokens and rate limits does not count.
    pub fn max_retry_wait(mut self, max_wait: Duration) -> Self {
        self.max_retry_wait = max_wait;
        self
    }

    /// Adds a limit on how often requests start. The clients that share `limit` count together.
    pub fn rate_limit(mut self, limit: &RateLimit) -> Self {
        self.rate_limits.push(limit.clone());
        self
    }

    /// Fails a read that exceeds `max_bytes` after any decompression by reqwest.
    ///
    /// There is no limit by default. Without [`status_from_body`](Self::status_from_body),
    /// the error occurs when you read the body, after [`RequestBuilder::send`] returns.
    ///
    /// A `text/event-stream` response has no limit here, but
    /// [`SseStream`](crate::SseStream) has one for each event. With
    /// [`status_from_body`](Self::status_from_body), a response that already has an error status
    /// passes an empty body to the function if the limit is exceeded.
    pub fn max_response_bytes(mut self, max_bytes: usize) -> Self {
        self.max_response_bytes = Some(max_bytes);
        self
    }

    /// Decides the status of a response from its body, for an API that answers 200 to a request
    /// that it refused.
    ///
    /// The function receives the status, the headers and the whole body, and returns the status
    /// that the response has from then on. Return 401 if the server refused the token and did not
    /// process the request, 429 if there were too many requests, another error status for another
    /// failure, and otherwise the status as it was. The client then acts as if the server had
    /// answered so, and `error_for_status` works.
    ///
    /// The client reads each body into memory for this, except that of a `text/event-stream`
    /// response, which keeps its status. If a 4xx or 5xx body cannot be read in five seconds,
    /// the function receives an empty slice. The caller can still read the original response.
    /// If the five seconds elapse, read the body promptly because `read_timeout` keeps running.
    pub fn status_from_body(
        mut self,
        status: impl Fn(StatusCode, &HeaderMap, &[u8]) -> StatusCode + Send + Sync + 'static,
    ) -> Self {
        self.status_from_body = Some(Box::new(status));
        self
    }

    /// Uses `clock` for rate limits and retries. The default is the token source's clock, or
    /// [`SystemClock`] for a client without a token source.
    pub fn clock(mut self, clock: impl Clock + 'static) -> Self {
        self.clock = Some(Arc::new(clock));
        self
    }

    /// Creates the client.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Setup`] for the reasons of [`HttpClient::new`], for a header that cannot be
    /// sent, and if [`reqwest`](Self::reqwest) was combined with [`configure`](Self::configure)
    /// or [`follow_redirects`](Self::follow_redirects). Returns [`Error::Request`] if reqwest
    /// refuses the settings.
    ///
    /// # Panics
    ///
    /// With only the `rustls` feature, reqwest panics if [`configure`](Self::configure) was called
    /// without TLS settings and the process has no default crypto provider.
    /// With both TLS features off, building the default client can still panic if another
    /// dependency enables `reqwest/rustls-no-provider` and no crypto provider is available.
    /// See [`HttpClient::new`].
    pub fn build(self) -> Result<HttpClient, Error> {
        let origin = parse_base(&self.base)?;
        let credential = Credential::new(self.auth)?;

        let mut headers = HeaderMap::new();
        for (name, value, secret) in self.headers {
            let name = header_name(&name)?;
            let value = if secret {
                secret_value(&value)
            } else {
                HeaderValue::try_from(value).ok()
            };
            let value = value
                .ok_or_else(|| Error::Setup(format!("invalid value for the header {name}")))?;
            headers.insert(name, value);
        }

        let defaults = self.configure.is_empty() && self.redirects.is_none();
        let http = match self.http {
            Some(http) if defaults => http,
            Some(_) => {
                let reason = "cannot combine `configure` or `follow_redirects` with `reqwest`";
                return Err(Error::Setup(reason.into()));
            },
            None => {
                let builder = if self.configure.is_empty() {
                    checked_builder(&self.base)?
                } else {
                    require_tls(&self.base)?;
                    default_builder()
                };
                let mut builder = self
                    .configure
                    .into_iter()
                    .fold(builder, |http, change| change(http));
                if let Some(policy) = self.redirects {
                    builder = builder.redirect(Policy::custom(move |attempt| {
                        let _ = REDIRECTED.try_with(|redirected| redirected.set(true));
                        policy.redirect(attempt)
                    }));
                }
                builder.build()?
            },
        };

        let clock = self
            .clock
            .or_else(|| credential.source().map(|source| Arc::clone(source.clock())))
            .unwrap_or_else(|| Arc::new(SystemClock));

        Ok(HttpClient {
            shared: Arc::new(Shared {
                http,
                base: origin.as_str().trim_end_matches('/').to_owned(),
                origin,
                credential,
                headers,
                before_send: self.before_send,
                resend: self.resend,
                max_retries: self.max_retries,
                max_retry_wait: self.max_retry_wait,
                rate_limits: self.rate_limits,
                max_response_bytes: self.max_response_bytes,
                status_from_body: self.status_from_body,
                clock,
            }),
        })
    }
}

impl fmt::Debug for HttpClientBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpClientBuilder").finish_non_exhaustive()
    }
}

/// Creates a client with the default settings that can send to `url`.
pub fn default_client(url: &str) -> Result<reqwest::Client, Error> {
    Ok(checked_builder(url)?.build()?)
}

fn checked_builder(url: &str) -> Result<ClientBuilder, Error> {
    require_tls(url)?;

    // reqwest would panic.
    #[cfg(all(feature = "rustls", not(feature = "tls")))]
    if CryptoProvider::get_default().is_none() {
        let reason = "without the `tls` feature, HTTPS needs a `rustls::ClientConfig` or a default \
                      crypto provider";
        return Err(Error::Setup(reason.into()));
    }

    Ok(default_builder())
}

// Without TLS, reqwest reports a connection failure that would trigger retries.
fn require_tls(url: &str) -> Result<(), Error> {
    let is_https = Url::parse(url).is_ok_and(|url| url.scheme() == "https");
    if is_https && !cfg!(feature = "rustls") {
        let reason = "an https address needs the `tls` or `rustls` feature of kelson-http-client";
        return Err(Error::Setup(reason.into()));
    }

    Ok(())
}

fn default_builder() -> ClientBuilder {
    reqwest::Client::builder()
        .user_agent(concat!("kelson-http-client/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .redirect(Policy::none())
        // Only Resend decides whether to repeat a request, even after HTTP/2 REFUSED_STREAM.
        .retry(retry::never())
        // Keep the query private even if the application enables redirects.
        .referer(false)
}

fn parse_base(base: &str) -> Result<Url, Error> {
    let url = Url::parse(base)
        .map_err(|error| Error::Setup(format!("invalid address of the API: {error}")))?;
    let has_user = !url.username().is_empty() || url.password().is_some();
    if !matches!(url.scheme(), "http" | "https")
        || has_user
        || url.query().is_some()
        || url.fragment().is_some()
    {
        let reason = "the address of an API is an http or https URL without a user, query or \
                      fragment";
        return Err(Error::Setup(reason.into()));
    }

    Ok(url)
}
