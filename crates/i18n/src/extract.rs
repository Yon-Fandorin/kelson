//! The extractors of the request language for axum handlers.

use axum::{
    extract::FromRequestParts,
    http::{StatusCode, request::Parts},
};

use crate::{Language, RequestLanguage};

/// Takes the language of the request, which `kelson-http` adds to the requests of an `Http` that
/// has languages. Without one, such as in a layer put on the router that `Http` returns, the
/// response is 500 and the log tells how to add it.
impl<S: Send + Sync> FromRequestParts<S> for RequestLanguage {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, StatusCode> {
        let Some(requested) = parts.extensions.get::<Self>() else {
            tracing::error!(
                target: "kelson_i18n",
                "a handler asked for the request language, but Http has no languages or this ran \
                 outside the router of Http; call Http::texts or Http::languages"
            );

            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        };

        Ok(requested.clone())
    }
}

/// Takes the language of the request and counts as [`RequestLanguage::get`]. Without one, it
/// refuses the request as [`RequestLanguage`] does.
impl<S: Send + Sync> FromRequestParts<S> for Language {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, StatusCode> {
        let requested = RequestLanguage::from_request_parts(parts, state).await?;

        Ok(requested.get())
    }
}
