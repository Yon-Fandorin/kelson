//! Exchanges WebSocket text messages on Tokio and in browsers.
//!
//! Use [`connect`] for a URL or [`Connector`] to change the message limit. Enable
//! `json` to choose a Serde type for each message. Native programs can enable
//! `tls` for secure URLs, `rustls` to secure them with their own TLS settings and
//! `axum` for HTTP/1.1 upgrades.

#![cfg_attr(docsrs, feature(doc_cfg))]
#![cfg_attr(doctest, doc = include_str!("../README.md"))]

#[cfg(any(test, all(target_arch = "wasm32", target_os = "unknown")))]
mod browser;
mod close_reason;
mod error;
#[cfg(feature = "json")]
mod json;
mod message;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod native;

#[cfg(all(
    feature = "rustls",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
pub use rustls;
#[cfg(all(
    feature = "axum",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
pub use {
    self::native::{Upgraded, WebSocketUpgrade},
    axum,
};
#[cfg(feature = "json")]
pub use {serde, serde_json};

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub use self::browser::{Connector, WebSocket, WebSocketReceiver, WebSocketSender, connect};
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub use self::native::{
    ClientStream, Connector, IntoClientRequest, InvalidOrigin, Origin, WebSocket,
    WebSocketReceiver, WebSocketSender, allows_origin, connect, tokio, tungstenite,
};
pub use self::{error::WebSocketError, message::MAX_MESSAGE_SIZE};
