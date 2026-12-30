//! Finishes HTTP responses and replaces error bodies that could expose internal details.

use axum::{
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use kelson_error::{Error, ErrorExtension, Kind, RenderContext, Renderer, builtin};
use kelson_i18n::{__private::read_language, Language, RequestLanguage};
use mime::Mime;

// In http 1.6.0, colliding names can make an insert double the raw table once the
// names times five reach its size, and a table of 32,768 slots cannot grow. So an
// insert is safe with up to 6,553 names present. The request ID, compression's
// Vary, the method fallback's Allow, Content-Encoding or Content-Length and the
// Connection of the service or of hyper can be added after finishing, so up to
// four of them precede the last insert.
const MAX_FINISHED_HEADER_NAMES: usize = 6_553 - 4;

pub static VALIDATORS: [header::HeaderName; 5] = [
    header::ETAG,
    header::HeaderName::from_static("content-digest"),
    header::HeaderName::from_static("repr-digest"),
    header::HeaderName::from_static("digest"),
    header::HeaderName::from_static("content-md5"),
];

// Turns the outcome of a request into its response. `requested` is the language that the
// request's handlers could read, if `Http` has languages.
pub fn finish(
    result: kelson_error::Result<Response>,
    context: &RenderContext,
    requested: Option<&RequestLanguage>,
) -> Response {
    let read = requested.and_then(read_language);
    let finished = match result {
        // Vary and Cache-Control may be added.
        Ok(original) if original.extensions().get::<ErrorExtension>().is_some() => {
            with_room(original, 2)
        },
        // Vary and Content-Language may be added to what is kept.
        Ok(original) => normalize(original, context, if read.is_some() { 2 } else { 0 }),
        Err(error) => Some(error.into_http_response(context)),
    };

    let Some(mut response) = finished else {
        return fallback();
    };

    let added = if response.extensions().get::<ErrorExtension>().is_some() {
        add_error_headers(response.headers_mut())
    } else if let Some(language) = read {
        add_language_headers(&mut response, language)
    } else {
        Some(())
    };

    if added.is_none() {
        return fallback();
    }

    response
}

// Returns `response` if `added` more header names fit. Otherwise drops it before
// the caller can build a replacement.
fn with_room(response: Response, added: usize) -> Option<Response> {
    (response.headers().keys_len() <= MAX_FINISHED_HEADER_NAMES - added).then_some(response)
}

fn add_error_headers(headers: &mut HeaderMap) -> Option<()> {
    headers
        .try_append(header::VARY, HeaderValue::from_static("Accept-Language"))
        .ok()?;
    headers
        .try_insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))
        .ok()?;

    Some(())
}

// Names the language that a response depends on, for one that is not an error: caches have to
// key on the header, and `Content-Language` stays as the application set it. A 304 gets no
// `Content-Language`, because a cache would replace the stored one with it, and only the
// application knows the language of the stored body.
fn add_language_headers(response: &mut Response, language: Language) -> Option<()> {
    let status = response.status();
    let headers = response.headers_mut();
    headers
        .try_append(header::VARY, HeaderValue::from_static("Accept-Language"))
        .ok()?;
    if status != StatusCode::NOT_MODIFIED && !headers.contains_key(header::CONTENT_LANGUAGE) {
        let value = HeaderValue::from_str(language.as_str()).ok()?;
        headers.try_insert(header::CONTENT_LANGUAGE, value).ok()?;
    }

    Some(())
}

// Replaces a body that may reveal internal details with a problem. Returns `None` if the
// response lacks room for the extra headers. A response that keeps its body may need
// `kept` more header names.
fn normalize(original: Response, context: &RenderContext, kept: usize) -> Option<Response> {
    let status = original.status().as_u16();
    let replace = match status {
        // A 500 body can hold internal diagnostics whatever its type.
        500 => true,
        // axum sends its rejections as plain text and its route misses without a type, so a
        // body of another media type is the application's.
        400 | 404 | 405 | 413 | 415 | 422 => !names_other_media_type(original.headers()),
        _ => false,
    };

    if !replace {
        return with_room(original, kept);
    }

    // Never forward the decoder's text, which may include a value copied from the request.
    let error = match status {
        404 => Error::from_kind(Kind::NotFound),
        413 => Error::new(Kind::InvalidArgument, builtin::PAYLOAD_TOO_LARGE),
        500 => Error::from_kind(Kind::Internal),
        _ => Error::new(Kind::InvalidArgument, builtin::INVALID_REQUEST).with_status(status),
    };

    // Vary, Cache-Control, Content-Type and Content-Language may be added.
    let (mut retained, discarded) = with_room(original, 4)?.into_parts();
    // A body destructor can panic, so it runs before rendering reports the error.
    drop(discarded);
    let rendered = error.into_http_response(context);

    // Retain metadata such as Allow, Set-Cookie and response extensions.
    // The representation and its validators belong to the discarded body.
    let (parts, body) = rendered.into_parts();
    let headers = &mut retained.headers;
    for name in [
        header::CONTENT_LENGTH,
        header::CONTENT_ENCODING,
        header::CONTENT_RANGE,
        header::TRANSFER_ENCODING,
        header::TRAILER,
        header::LAST_MODIFIED,
        header::CONTENT_LANGUAGE,
        header::CONTENT_LOCATION,
    ]
    .iter()
    .chain(&VALIDATORS)
    {
        headers.remove(name);
    }

    for name in parts.headers.keys() {
        let mut values = parts.headers.get_all(name).iter();
        let first = values.next()?;
        headers.try_insert(name, first.clone()).ok()?;
        for value in values {
            headers.try_append(name, value.clone()).ok()?;
        }
    }

    retained.extensions.extend(parts.extensions);
    retained.status = parts.status;

    Some(Response::from_parts(retained, body))
}

// Returns whether `headers` hold one `Content-Type` that names a media type other than
// `text/plain`. A repeated `Content-Type` names none.
fn names_other_media_type(headers: &HeaderMap) -> bool {
    let mut values = headers.get_all(header::CONTENT_TYPE).iter();
    let (Some(value), None) = (values.next(), values.next()) else {
        return false;
    };

    let Ok(value) = value.to_str() else {
        return false;
    };

    // The parameters do not change the type, and `Mime` rejects the space that HTTP allows
    // before the semicolon.
    let essence = value.split_once(';').map_or(value, |(essence, _)| essence);

    // `Mime` accepts an empty subtype.
    essence
        .trim()
        .parse::<Mime>()
        .is_ok_and(|mime| mime.subtype() != "" && mime.essence_str() != "text/plain")
}

// Builds a 500 with the default renderer. A custom renderer can itself panic, so this path never
// calls one.
pub fn fallback() -> Response {
    let internal = Error::from_kind(Kind::Internal);
    let renderer = Renderer::default();
    let rendered = renderer.render(&internal, &RenderContext::default());
    let mut response = (
        StatusCode::INTERNAL_SERVER_ERROR,
        [
            (header::CONTENT_TYPE, renderer.content_type()),
            (header::CONTENT_LANGUAGE, "en"),
        ],
        renderer.http_body(&rendered).to_string(),
    )
        .into_response();
    let _ = add_error_headers(response.headers_mut());
    internal.report("http", &rendered);

    response
}
