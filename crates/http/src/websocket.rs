//! WebSocket upgrades with admission and shutdown managed by [`crate::Http`].

mod upgrade;

pub use kelson_websocket::{Upgraded, WebSocket, allows_origin};

pub use self::upgrade::Upgrade;
