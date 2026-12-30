//! Check the HTTP requests of a loopback listener, or of a reverse proxy in front of it, with
//! [`LocalGate`], or match a WebSocket upgrade against an explicit list with [`allows_origin`].
//! Both tell web pages apart by their [`Origin`]. These checks cannot identify a user, since
//! native clients can supply their own headers.
//!
//! [`bearer_token`] reads the token of a request, and [`BearerToken`] checks for the one
//! token that a service accepts.
//!
//! On Linux and macOS, `check_same_user` checks the operating system credentials
//! of a connected Unix socket before either side exchanges messages.

// Run the package README examples.
#![cfg_attr(doctest, doc = include_str!("../README.md"))]

mod bearer;
mod headers;
mod local;
mod origin;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod uds;
mod websocket;

pub use http;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use tokio;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use self::uds::check_same_user;
pub use self::{
    bearer::{BearerToken, InvalidBearer, bearer_token},
    local::{Destination, LocalGate, Refusal},
    origin::{InvalidOrigin, Origin},
    websocket::allows_origin,
};
