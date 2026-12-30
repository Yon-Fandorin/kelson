#![cfg_attr(docsrs, feature(doc_cfg))]

//! A Tokio HTTP client with token renewal, OAuth 2.0, retries, rate limits and server-sent events.
//!
//! ```no_run
//! use kelson_http_client::{Auth, Error, HttpClient, SecretString};
//!
//! async fn open_orders(key: SecretString) -> Result<String, Error> {
//!     let shop = HttpClient::new("https://api.example.com/v1", Auth::header("x-api-key", key))?;
//!     let response = shop.get("/orders").query(&[("status", "open")]).send().await?;
//!
//!     Ok(response.error_for_status()?.text().await?)
//! }
//! ```
//!
//! By default, the credential goes only to the scheme, host and port given to [`HttpClient::new`].
//! Check for 3xx responses separately. The client returns them without following redirects.
//!
//! Pass a [`TokenSource`] in place of [`Auth`] to share token renewals between requests.
//! Use [`OAuth2`] for standard grants or [`TokenSource::builder`] for a custom issuer.
//! See [`Resend`] for the retry policy of each HTTP method. A [`RateLimit`] counts every attempt.
//! To read server-sent events, pass the response to [`SseStream::new`].
//!
//! Requests go through the proxy in `HTTPS_PROXY` or `HTTP_PROXY`, if one is set. To follow the
//! proxy settings of Windows and macOS as well, enable the `system-proxy` feature of reqwest in
//! your application.
//!
//! ## Features
//!
//! | Feature | What it adds |
//! | --- | --- |
//! | `tls` (default) | HTTPS with rustls, aws-lc-rs and the certificates of the operating system |
//! | `rustls` | HTTPS with your own rustls settings and crypto provider |
//! | `http2` | HTTP/2 support through `reqwest/http2` |
//!
//! HTTP/1.1 is the default. Enable the `http2` feature to negotiate HTTP/2
//! over TLS. Cargo combines features, so other reqwest clients in the same
//! build can also negotiate HTTP/2, and `kelson-http` accepts cleartext HTTP/2.
//! If another dependency enables `reqwest/http2`, the same applies. To keep
//! one client on HTTP/1.1, use `.configure(|http| http.http1_only())`.
//!
//! With `rustls` but without `tls`, pass a `rustls::ClientConfig` to `tls_backend_preconfigured` in
//! [`HttpClientBuilder::configure`], and a client with such settings to [`OAuth2::reqwest`].
//! You can also install a default crypto provider for the process. Otherwise a
//! client cannot be created, and reqwest panics if `configure` was called without these settings.
//! Without either TLS feature, the built-in client supports only `http` addresses.
//! If another dependency enables `reqwest/rustls-no-provider` without a crypto provider,
//! install a default provider before building the client. Otherwise reqwest can panic
//! even for `http` addresses.

#![cfg_attr(doctest, doc = include_str!("../README.md"))]

mod auth;
mod client;
mod error;
mod oauth2;
mod rate_limit;
mod request;
mod resend;
mod sse;
mod token;

pub use http;
pub use kelson_secret::SecretString;
pub use kelson_time::Clock;
pub use reqwest;
#[cfg(feature = "rustls")]
pub use rustls;
pub use serde;

pub use self::{
    auth::Auth,
    client::{HttpClient, HttpClientBuilder},
    error::{BoxError, Error},
    oauth2::{OAuth2, sign_in::SignIn},
    rate_limit::RateLimit,
    request::{Attempt, RequestBuilder, SendHandler},
    resend::{Resend, retry_after},
    sse::{SseDecoder, SseError, SseEvent, SseStream},
    token::{
        Token,
        source::{TokenSource, TokenSourceBuilder},
        store::TokenStore,
    },
};
