//! `kelson_websocket::connect` in a browser, against the server in `tests/web/server.rs`.
//!
//! Run the server in a separate terminal and stop it after the tests. The tests need
//! `wasm-bindgen-test-runner` of the locked `wasm-bindgen` version and a WebDriver
//! for your browser.
//!
//! ```sh
//! # Run this in the first terminal.
//! cargo run -p kelson-websocket --example web_test_server
//!
//! # Run the tests in the second terminal.
//! CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
//!     cargo test -p kelson-websocket --features json --target wasm32-unknown-unknown --test web
//! ```

#![cfg(test)]
#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]

mod close;
mod connection;
#[cfg(feature = "json")]
mod json;
mod limits;
mod queue;
mod send;
mod support;
