use std::ops::{Deref, DerefMut};

use axum::{
    extract::{self, FromRequest, FromRequestParts, Request},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Response},
};
use serde::{Serialize, de::DeserializeOwned};

use super::rejection::{invalid_request, json_error, path_error};
use crate::Error;

/// Route parameters from [`axum::extract::Path`], with rejections as [`Error`](struct@Error).
/// With `Option<Path<u64>>`, a route without an ID gives `None`.
/// Axum can still reject a struct with missing required fields inside `Option<Path<T>>`.
#[derive(Debug)]
pub struct Path<T>(pub T);

/// Query parameters from [`axum::extract::Query`], with rejections as [`Error`](struct@Error).
#[derive(Debug, Clone, Copy, Default)]
pub struct Query<T>(pub T);

/// A JSON request body from [`axum::Json`], with rejections as [`Error`](struct@Error).
/// Put this argument last. `Option<Json<T>>` accepts a missing content type as `None`.
///
/// On a type mismatch (HTTP 422), the default response includes a JSON Pointer to
/// the first error. A missing field points to its containing object. When Serde
/// buffers input, as with `#[serde(flatten)]` or internally tagged enums, the
/// pointer can also refer to the enclosing object. The empty pointer refers to
/// the whole body. If the path is unavailable, the response omits `errors`.
///
/// Map keys come from the request. If the path ends in an enum variant, the
/// pointer stops at the enum to avoid exposing a string value.
///
/// For example, sending `{"qty":"three"}` for a `u32` quantity gives this field error.
///
/// ```json
/// {"pointer":"/qty","code":"validation.type"}
/// ```
///
/// As a response, `Json(value)` uses axum's serializer. If serialization fails, the response
/// uses `kelson.internal` to keep the serializer's error message private.
#[derive(Debug, Clone, Copy, Default)]
pub struct Json<T>(pub T);

macro_rules! impl_deref {
    ($extractor:ident) => {
        impl<T> Deref for $extractor<T> {
            type Target = T;

            fn deref(&self) -> &T {
                &self.0
            }
        }

        impl<T> DerefMut for $extractor<T> {
            fn deref_mut(&mut self) -> &mut T {
                &mut self.0
            }
        }
    };
}

impl_deref!(Path);
impl_deref!(Query);
impl_deref!(Json);

impl<T: DeserializeOwned + Send, S: Send + Sync> FromRequestParts<S> for Path<T> {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Error> {
        extract::Path::from_request_parts(parts, state)
            .await
            .map(|extract::Path(value)| Self(value))
            .map_err(|error| path_error(error.status()))
    }
}

impl<T: DeserializeOwned + Send + 'static, S: Send + Sync> extract::OptionalFromRequestParts<S>
    for Path<T>
{
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Option<Self>, Error> {
        Option::<extract::Path<T>>::from_request_parts(parts, state)
            .await
            .map(|path| path.map(|extract::Path(value)| Self(value)))
            .map_err(|error| path_error(error.status()))
    }
}

impl<T: DeserializeOwned, S: Send + Sync> FromRequestParts<S> for Query<T> {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Error> {
        extract::Query::from_request_parts(parts, state)
            .await
            .map(|extract::Query(value)| Self(value))
            .map_err(|error| invalid_request(error.status(), "The query parameters are not valid."))
    }
}

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Json<T> {
    type Rejection = Error;

    async fn from_request(request: Request, state: &S) -> Result<Self, Error> {
        axum::Json::from_request(request, state)
            .await
            .map(|axum::Json(value)| Self(value))
            .map_err(json_error)
    }
}

impl<T: DeserializeOwned, S: Send + Sync> extract::OptionalFromRequest<S> for Json<T> {
    type Rejection = Error;

    async fn from_request(request: Request, state: &S) -> Result<Option<Self>, Error> {
        Option::<axum::Json<T>>::from_request(request, state)
            .await
            .map(|json| json.map(|axum::Json(value)| Self(value)))
            .map_err(json_error)
    }
}

impl<T: Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        let response = axum::Json(self.0).into_response();
        // Axum puts the serializer's error message in the body of its 500 response.
        if response.status() == StatusCode::INTERNAL_SERVER_ERROR {
            return Error::msg("failed to serialize the JSON response").into_response();
        }

        response
    }
}
