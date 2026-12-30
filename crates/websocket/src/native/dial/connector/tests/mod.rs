//! Tests secure WebSocket connections with a private certificate authority.

#![cfg(feature = "rustls")]

#[cfg(feature = "tls")]
mod configuration;
mod exchange;
mod handshake;
mod support;
#[path = "../../../../../tests/support/tls.rs"]
mod tls_support;
