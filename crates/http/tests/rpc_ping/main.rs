//! Runs the `rpc_ping` example over slow and silent connections.

#![cfg(test)]

mod connections;
// The tests use the example's routes and silence limit but never run its `main`.
#[allow(dead_code)]
#[path = "../../examples/rpc_ping.rs"]
mod rpc_ping;
