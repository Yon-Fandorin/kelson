//! Binds section names to application types before any global installation.

mod diagnostics;
mod error;
mod logging;
mod prepared;
mod registry;
mod rust_log;

pub use self::{
    error::StartupError,
    prepared::LogLayers,
    registry::{Registry, State, defaults},
};
