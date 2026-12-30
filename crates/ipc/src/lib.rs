#![cfg_attr(docsrs, feature(doc_cfg))]

//! Exchanges bytes with local processes through Tokio streams.
//!
//! The API is available on native targets. The application chooses how to
//! frame messages.
#![cfg_attr(
    not(all(target_arch = "wasm32", target_os = "unknown")),
    doc = r#"
Use [`stdio()`] in a child and [`spawn`] or [`SpawnOptions`] in its parent.
The parent can [wait](Child::wait) for the child without closing its pipes
or [shut it down](Child::shutdown) with a deadline for forced termination.

On Linux and macOS, `UdsListener` and `connect_uds` check the peer's user ID
before returning a Unix stream.
"#
)]
#![cfg_attr(
    all(doctest, not(all(target_arch = "wasm32", target_os = "unknown"))),
    doc = include_str!("../README.md")
)]

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod child;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
mod stdio;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod uds;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub use tokio;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use self::uds::{UdsListener, connect_uds};
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub use self::{
    child::{Child, SpawnOptions, spawn},
    stdio::stdio,
};
