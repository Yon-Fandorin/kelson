//! Checks requests that reach a loopback listener, directly or through a reverse proxy.
//!
//! The table tests use `127.0.0.1:8000` and the proxied origins in `support::gate`.

#![cfg(test)]

mod browser;
mod forwarding;
mod listener;
mod proxied;
mod refusal;
mod support;
