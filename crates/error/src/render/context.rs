use std::{
    fmt,
    panic::{RefUnwindSafe, UnwindSafe},
    sync::Arc,
};

use kelson_i18n::{__private::current_language, Catalog, Language, RequestLanguage};

#[cfg(feature = "axum")]
use super::Renderer;

/// What the renderer needs to know about the current request.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct RenderContext {
    language: Option<Language>,
    // The language that is read at each render, in place of `language`.
    request_language: Option<RequestLanguage>,
    catalog: Option<Arc<dyn Catalog>>,
    #[cfg(feature = "axum")]
    renderer: Option<Arc<Renderer>>,
    /// The current trace id.
    pub trace_id: Option<String>,
}

// A render only reads the catalog and the renderer, so a caught panic leaves a context usable.
impl UnwindSafe for RenderContext {}
impl RefUnwindSafe for RenderContext {}

impl fmt::Debug for RenderContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("RenderContext");
        debug
            .field("language", &self.language)
            .field("request_language", &self.request_language)
            .field("catalog", &self.catalog.is_some());
        #[cfg(feature = "axum")]
        debug.field("renderer", &self.renderer);

        debug.field("trace_id", &self.trace_id).finish()
    }
}

impl RenderContext {
    /// Creates a context with nothing known about the request.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the language that [`Self::with_language`] set. Without it, a render translates
    /// nothing, except in a request of `kelson-http`, which has a language of its own.
    #[must_use]
    pub fn language(&self) -> Option<Language> {
        self.language
    }

    /// Sets the language to translate into, one of the application's
    /// [`Languages`](kelson_i18n::Languages).
    #[must_use]
    pub fn with_language(mut self, language: Language) -> Self {
        self.language = Some(language);
        self.request_language = None;

        self
    }

    /// Sets the trace id.
    #[must_use]
    pub fn with_trace_id(mut self, trace_id: impl Into<String>) -> Self {
        self.trace_id = Some(trace_id.into());

        self
    }
}

// Makes `context` translate into the language that `requested` holds at the time of each render,
// so that a later `RequestLanguage::set` still counts. It takes the place of
// `RenderContext::with_language`.
#[doc(hidden)]
pub fn with_request_language(
    mut context: RenderContext,
    requested: RequestLanguage,
) -> RenderContext {
    context.request_language = Some(requested);
    context.language = None;

    context
}

// Sets more translations of the application on `context`. In each language, they are looked for
// after those of the renderer's catalog and before kelson's own.
#[doc(hidden)]
pub fn with_catalog(mut context: RenderContext, catalog: impl Catalog) -> RenderContext {
    context.catalog = Some(Arc::new(catalog));

    context
}

// Makes the axum error responses of `context` render with `renderer`, in place of the
// process-wide one.
#[cfg(feature = "axum")]
#[doc(hidden)]
pub fn with_renderer(mut context: RenderContext, renderer: Arc<Renderer>) -> RenderContext {
    context.renderer = Some(renderer);

    context
}

// Returns the language that a render with `context` translates into.
pub fn language_to_render(context: &RenderContext) -> Option<Language> {
    context
        .request_language
        .as_ref()
        .map(current_language)
        .or(context.language)
}

// Returns the translations that `with_catalog` set.
pub fn catalog_of(context: &RenderContext) -> Option<&dyn Catalog> {
    context.catalog.as_deref()
}

// Returns the renderer that `with_renderer` set.
#[cfg(feature = "axum")]
pub fn renderer_of(context: &RenderContext) -> Option<&Renderer> {
    context.renderer.as_deref()
}
