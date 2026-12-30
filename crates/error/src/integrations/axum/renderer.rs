use std::{error::Error as StdError, fmt, sync::OnceLock};

use crate::{RenderContext, Renderer, render::renderer_of};

static RENDERER: OnceLock<Renderer> = OnceLock::new();

/// The process already has an HTTP error renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpRendererAlreadySet;

impl fmt::Display for HttpRendererAlreadySet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the HTTP error renderer is already set")
    }
}

impl StdError for HttpRendererAlreadySet {}

/// Sets the process-wide renderer for axum's `IntoResponse` at startup. A request of `kelson-http`
/// whose `Http` was given a renderer of its own uses that one instead. The first error response
/// that needs this renderer installs the default one if none was set.
///
/// # Errors
///
/// Returns [`HttpRendererAlreadySet`] if a previous call or error response installed a
/// renderer. The original renderer stays in effect.
pub fn init_http_renderer(renderer: Renderer) -> Result<(), HttpRendererAlreadySet> {
    RENDERER.set(renderer).map_err(|_| HttpRendererAlreadySet)
}

// Returns the renderer of `context`, or the process-wide one. The first call that needs the latter
// installs the default one if none was set.
pub fn renderer_for(context: &RenderContext) -> &Renderer {
    renderer_of(context).unwrap_or_else(|| RENDERER.get_or_init(Renderer::default))
}
