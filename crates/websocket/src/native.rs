#[cfg(feature = "axum")]
mod axum;
mod close;
mod close_on_error;
mod close_reply;
mod config;
mod connection;
mod dial;
mod failure;
mod handshake;
mod keep_alive;
mod receive;
mod refusal;
mod send;
mod socket;
mod split;
mod stream;
mod transport;

pub use kelson_auth::{InvalidOrigin, Origin, allows_origin};
pub use tokio;
pub use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest};

#[cfg(feature = "axum")]
pub use self::axum::{Upgraded, WebSocketUpgrade};
pub use self::{
    dial::{ClientStream, Connector, connect},
    socket::WebSocket,
    split::{WebSocketReceiver, WebSocketSender},
};
