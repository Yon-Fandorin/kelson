//! Same-user connections over Unix domain sockets.

mod connect;
mod listener;
mod socket_path;

pub use self::{connect::connect_uds, listener::UdsListener};
