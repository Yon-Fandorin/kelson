use std::sync::Arc;

use axum::{
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};

use super::{renderer::renderer_for, scope};
use crate::{Error, RenderContext};

/// The original error, kept so middleware can recognize and inspect an error response.
#[derive(Debug, Clone)]
pub struct ErrorExtension(pub Arc<Error>);

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let context = scope::current();

        self.into_http_response(&context)
    }
}

impl Error {
    /// Reports this error once and renders an axum response with request context.
    /// Uses the same renderer as `IntoResponse` does in that context.
    pub fn into_http_response(self, context: &RenderContext) -> Response {
        let renderer = renderer_for(context);
        let rendered = renderer.render(&self, context);
        let status =
            StatusCode::from_u16(rendered.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = renderer.http_body(&rendered).to_string();
        let mut response = (status, Body::from(body)).into_response();

        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(renderer.content_type()),
        );
        if let Some(language) = &rendered.language
            && let Ok(value) = HeaderValue::from_str(language.as_str())
        {
            headers.insert(header::CONTENT_LANGUAGE, value);
        }

        if let Some(seconds) = rendered.retry_after_seconds() {
            headers.insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }

        self.report("http", &rendered);
        response
            .extensions_mut()
            .insert(ErrorExtension(Arc::new(self)));

        response
    }
}
