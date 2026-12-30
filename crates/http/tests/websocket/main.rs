//! Serves HTTP and WebSocket text on one listener.

#![cfg(test)]

mod connections;
mod shutdown;
mod support;
mod upgrade;
