//! Configures error rendering and builds HTTP response bodies.

use std::{fmt, sync::Arc};

use kelson_i18n::Catalog;
use serde_json::Value;

use super::{
    Problem, RenderContext, Rendered, ResponseField, problem::problem_details,
    rendered::render_error,
};
use crate::Error;

type BodyFn = Arc<dyn Fn(&Rendered) -> Value + Send + Sync>;

/// A renderer for errors with translations and a documentation link.
/// It decides which fields to include in responses. By default it uses kelson's built-in English
/// and Korean messages when given a language. It has no application catalog and enables no
/// optional [`ResponseField`]s.
#[derive(Clone, Default)]
pub struct Renderer {
    catalog: Option<Arc<dyn Catalog>>,
    docs_url: Option<String>,
    fields: Vec<ResponseField>,
    body: Option<BodyFn>,
}

impl fmt::Debug for Renderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Renderer")
            .field("catalog", &self.catalog.is_some())
            .field("docs_url", &self.docs_url)
            .field("fields", &self.fields)
            .field("body", &self.body.is_some())
            .finish()
    }
}

impl Renderer {
    /// Creates a renderer without an application catalog or a documentation link.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Uses `catalog` for the application's translations, such as the `all()` of a `texts!`
    /// module, including those of field violations. Each public violation uses its own code and
    /// arguments, and keeps its detail where no translation exists.
    ///
    /// [`Renderer::render`] tells the order of translations.
    #[must_use]
    pub fn with_catalog(mut self, catalog: impl Catalog) -> Self {
        self.catalog = Some(Arc::new(catalog));

        self
    }

    /// Sets the documentation link. `{code}` is replaced with the error code, and the result
    /// becomes the Problem Details `type`, which this turns on.
    #[must_use]
    pub fn with_docs_url(mut self, url: impl Into<String>) -> Self {
        self.docs_url = Some(url.into());

        self.include([ResponseField::Type])
    }

    /// Adds optional members to responses.
    ///
    /// ```
    /// use kelson_error::{Renderer, ResponseField};
    ///
    /// let renderer = Renderer::new().include([ResponseField::Help, ResponseField::TraceId]);
    /// ```
    #[must_use]
    pub fn include(mut self, fields: impl IntoIterator<Item = ResponseField>) -> Self {
        for field in fields {
            if !self.fields.contains(&field) {
                self.fields.push(field);
            }
        }

        self
    }

    /// Sets a custom HTTP response body and keeps the status and `Retry-After` header.
    /// The function receives only what clients may see. When you pass this renderer to
    /// `kelson_jsonrpc::JsonRpcError`, the same function supplies the entire `data` member.
    ///
    /// ```
    /// use kelson_error::Renderer;
    /// use kelson_error::serde_json::json;
    ///
    /// let renderer = Renderer::new().with_body(|error| {
    ///     json!({ "error": { "code": error.code, "message": error.detail } })
    /// });
    /// ```
    #[must_use]
    pub fn with_body(mut self, body: impl Fn(&Rendered) -> Value + Send + Sync + 'static) -> Self {
        self.body = Some(Arc::new(body));

        self
    }

    /// Renders `error` for the request described by `context`.
    ///
    /// Only public errors (see [`Error::is_public`]) show their arguments, message, help, and
    /// violations; the rest show the kind's common message.
    ///
    /// With a [language](RenderContext::with_language) or in a request of `kelson-http`, the
    /// renderer tries the requested language and its parents (such as `pt` for `pt-BR`), then the
    /// default language and its parents, skipping duplicates. In each, the
    /// [catalog](Renderer::with_catalog) comes first, then, in a request of `kelson-http`, the
    /// translations of its `Http::texts`, then kelson's own English and Korean messages. A public
    /// error without a translation shows its own public message, and one without that the message
    /// of its kind.
    ///
    /// kelson's own messages serve every code of kelson, its kinds and the HTTP statuses, also
    /// without a catalog. The public message and help that such an error carries are kelson's
    /// English for it, so they stand in place of the built-in English ones.
    ///
    /// `kelson.invalid_request` has other messages of its own for the statuses 405 and 415.
    ///
    /// Replacing a message of kelson in a catalog suppresses its built-in help in that language,
    /// and help then comes from the next language that has some. A built-in message that is the
    /// message of a kind follows the catalog's message of that kind.
    #[must_use]
    pub fn render(&self, error: &Error, context: &RenderContext) -> Rendered {
        render_error(
            error,
            context,
            self.catalog.as_deref(),
            self.docs_url.as_deref(),
        )
    }

    /// Renders `error` as RFC 9457 Problem Details, with the members this renderer includes.
    /// A custom body ([`Renderer::with_body`]) does not apply; use [`Renderer::http_body`] for
    /// what HTTP sends.
    #[must_use]
    pub fn problem(&self, error: &Error, context: &RenderContext) -> Problem {
        self.problem_from(&self.render(error, context))
    }

    /// Builds Problem Details for an error already rendered.
    #[must_use]
    pub fn problem_from(&self, rendered: &Rendered) -> Problem {
        problem_details(rendered, &self.fields)
    }

    /// Returns the HTTP response body for `rendered`: the custom body, or Problem Details.
    #[must_use]
    pub fn http_body(&self, rendered: &Rendered) -> Value {
        self.custom_body(rendered).unwrap_or_else(|| {
            serde_json::to_value(self.problem_from(rendered)).unwrap_or(Value::Null)
        })
    }

    /// Returns the HTTP `Content-Type` of [`Renderer::http_body`]: `application/problem+json`, or
    /// `application/json` with a custom body.
    #[must_use]
    pub fn content_type(&self) -> &'static str {
        if self.body.is_some() {
            "application/json"
        } else {
            "application/problem+json"
        }
    }

    /// Returns the custom body and selected fields for other response formats.
    #[doc(hidden)]
    #[must_use]
    pub fn __body_and_fields<'a>(
        &'a self,
        rendered: &Rendered,
    ) -> (Option<Value>, &'a [ResponseField]) {
        (self.custom_body(rendered), &self.fields)
    }

    // Returns the custom body, if `Renderer::with_body` set one.
    fn custom_body(&self, rendered: &Rendered) -> Option<Value> {
        self.body.as_ref().map(|body| body(rendered))
    }
}

impl Error {
    /// Renders the error with `renderer`, for terminals and tools that have no request.
    #[must_use]
    pub fn render(&self, renderer: &Renderer, context: &RenderContext) -> Rendered {
        renderer.render(self, context)
    }
}
