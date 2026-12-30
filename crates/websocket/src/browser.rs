//! Connects through the browser's WebSocket. Native tests compile only the modules
//! that can run without a browser.

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod connection;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod connector;
mod events;
mod output;
mod queue;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod receiver;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod sender;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod socket;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod timer;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub use self::{
    connector::{Connector, connect},
    receiver::WebSocketReceiver,
    sender::WebSocketSender,
    socket::WebSocket,
};
