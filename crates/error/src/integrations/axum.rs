//! Axum extractors and the HTTP response they share with handler errors.

mod extract;
mod rejection;
mod renderer;
mod response;
mod scope;

pub use self::{
    extract::{Json, Path, Query},
    renderer::{HttpRendererAlreadySet, init_http_renderer},
    response::ErrorExtension,
};
