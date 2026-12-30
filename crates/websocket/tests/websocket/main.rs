//! WebSocket connections, including the handshake, messages, limits, split halves, keep-alive and
//! closing.

#![cfg(test)]

mod close;
mod connect;
mod error;
mod gate;
mod handshake;
mod keep_alive;
mod late_pong;
mod limits;
mod pong_failure;
mod receive;
mod send;
#[path = "../support/slow_link.rs"]
mod slow_link;
mod split;
mod support;
