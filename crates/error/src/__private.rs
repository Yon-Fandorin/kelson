//! Generated macro code and `kelson-http` use these items, which are outside the public API.

mod as_dyn_error;
mod display;

pub use inventory;

pub use self::{
    as_dyn_error::AsDynError,
    display::{DisplayField, DisplayPath},
};
#[cfg(feature = "axum")]
pub use crate::render::with_renderer;
pub use crate::{
    registry::Registration,
    render::{with_catalog, with_request_language},
};
