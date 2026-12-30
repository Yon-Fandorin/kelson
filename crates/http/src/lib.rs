#![cfg_attr(docsrs, feature(doc_cfg))]

//! Apply HTTP defaults to an axum router with [`Http`]. Pass a lifecycle
//! handle to [`Http::into_router`] and serve the result with axum.
//!
//! ```
//! use kelson_http::{Http, axum::{Router, routing::get}, lifecycle::Lifecycle};
//!
//! let mut lifecycle = Lifecycle::new();
//! let routes = Router::new().route("/", get(|| async { "hello" }));
//! let router = Http::new(routes).into_router(lifecycle.handle());
//! lifecycle.mark_ready();
//! ```
//!
//! [`Http::languages`] chooses the language of each request, which errors use and handlers can
//! take as an argument. With the `i18n` feature, `Http::texts` also translates errors from
//! `texts!`. [`Http::renderer`] turns on optional response fields.
//!
//! The default `compression` feature enables gzip unless [`Http::without_compression`]
//! disables it. The default `opentelemetry` feature reads W3C trace context and baggage.
//! Without it, [`Http`] still creates the `http.request` tracing span and generates a
//! random trace ID for the span and [`error::ResponseField::TraceId`].

// Run the package README examples.
#![cfg_attr(doctest, doc = include_str!("../README.md"))]

mod http;
mod unavailable;
#[cfg(feature = "websocket")]
pub mod websocket;

pub use axum;
pub use kelson_auth::{Destination, InvalidOrigin, LocalGate, Origin, Refusal};
pub use kelson_error as error;
pub use kelson_i18n as i18n;
pub use kelson_lifecycle as lifecycle;
#[cfg(feature = "websocket")]
pub use kelson_websocket;
pub use tokio;
pub use tower;

pub use self::http::{Http, RequestContext, RequestTimeout};
