//! Owns startup, admission, the service task and final telemetry shutdown.

mod builder;
mod context;
mod error;
#[cfg(feature = "http")]
mod http;
mod runtime;

#[cfg(feature = "http")]
pub use self::http::HttpApp;
pub use self::{
    builder::App,
    context::{Context, UnregisteredConfig},
    error::{RunError, TaskError},
};
