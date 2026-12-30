//! TLS for `wss://` URLs.

mod config;
mod connect;
#[cfg(feature = "tls")]
mod platform;

#[cfg(feature = "tls")]
pub use self::platform::platform_config;
pub use self::{config::ConfigSource, connect::connect};
