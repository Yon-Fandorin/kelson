//! Runs the loop of the `reconnect` example against a session server in memory.

#![cfg(test)]

// The test calls the loop of the example, not its `main`.
#[allow(dead_code)]
#[path = "../../examples/reconnect.rs"]
mod example;
mod feed;
mod follow;
mod server;
