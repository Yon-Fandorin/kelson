use std::sync::Arc;

use axum::http::HeaderMap;
#[cfg(feature = "i18n")]
use kelson_error::__private::with_catalog;
use kelson_error::{
    __private::{with_renderer, with_request_language},
    RenderContext, Renderer,
};
use kelson_i18n::{
    __private::{english, request_language},
    Languages, RequestLanguage,
};

#[cfg(feature = "i18n")]
use super::translations::{ModuleTexts, Translations};

// Request languages and error rendering settings from `Http`.
#[derive(Clone, Debug)]
pub struct Rendering {
    // The languages that requests choose from. Without them, errors are English and there is no
    // request language to ask for.
    languages: Option<Languages>,

    // The renderer and the translations that every request's context starts from.
    base: RenderContext,
}

impl Rendering {
    pub fn new(
        languages: Option<Languages>,
        renderer: Option<Arc<Renderer>>,
        #[cfg(feature = "i18n")] texts: Vec<&'static dyn ModuleTexts>,
    ) -> Self {
        #[cfg(feature = "i18n")]
        let languages = languages.or_else(|| texts.first().map(|texts| texts.languages()));

        let mut base = RenderContext::new();
        if let Some(renderer) = renderer {
            base = with_renderer(base, renderer);
        }

        #[cfg(feature = "i18n")]
        if !texts.is_empty() {
            base = with_catalog(base, Translations(texts));
        }

        Self { languages, base }
    }

    // Returns the context of a request's errors, and the language that its handlers may read and
    // change.
    pub fn request(
        &self,
        headers: &HeaderMap,
        trace_id: impl Into<String>,
    ) -> (RenderContext, Option<RequestLanguage>) {
        // Without a usable header this is the default language, so errors are translated.
        let languages = self.languages.unwrap_or_else(english);
        let requested = request_language(languages, languages.for_headers(headers));
        let context = self.base.clone().with_trace_id(trace_id);
        let context = with_request_language(context, requested.clone());

        (context, self.languages.is_some().then_some(requested))
    }
}
