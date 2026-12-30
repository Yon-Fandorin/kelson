//! A client that gives up on a WebSocket peer that went silent.

#![cfg(test)]

mod silence;
// Linux would take a few MiB of a large message at once and show nothing moving while they leave,
// so this needs the socket option that `Connector::connect` sets, and real TCP.
#[cfg(any(target_os = "linux", target_os = "android"))]
mod slow_tcp;
