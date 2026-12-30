//! Renders public errors, HTTP Problem Details, terminal text and log events.

mod arguments;
mod capped;
mod context;
mod lookup;
mod messages;
mod problem;
mod rendered;
mod renderer;
mod report;
mod response_field;

#[cfg(feature = "axum")]
pub use self::context::{renderer_of, with_renderer};
#[cfg(feature = "testkit")]
pub use self::messages::find as built_in_message;
pub use self::{
    context::{RenderContext, with_catalog, with_request_language},
    problem::Problem,
    rendered::Rendered,
    renderer::Renderer,
    response_field::ResponseField,
};
