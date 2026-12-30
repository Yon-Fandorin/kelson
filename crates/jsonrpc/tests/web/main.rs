//! `Connection::from_websocket` in a browser, against the server in `tests/web/server.rs`.
//!
//! Run the server in a separate terminal and stop it after the tests. The tests need
//! `wasm-bindgen-test-runner` of the locked `wasm-bindgen` version and a WebDriver
//! for your browser.
//!
//! ```sh
//! # Run this in the first terminal.
//! cargo run --locked -p kelson-jsonrpc --example jsonrpc_web_test_server --features websocket
//!
//! # Run the tests in the second terminal.
//! CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
//!     cargo test --locked -p kelson-jsonrpc --target wasm32-unknown-unknown \
//!     --no-default-features --features websocket --test web
//! ```

#![cfg(test)]
#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]

mod close;
mod connection;
mod queue;
mod support;
