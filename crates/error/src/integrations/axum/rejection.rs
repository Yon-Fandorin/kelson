//! Maps Axum rejections to errors without quoting rejected values.

use std::{error::Error as StdError, iter};

use axum::{extract::rejection::JsonRejection, http::StatusCode};
use serde_path_to_error::{Error as PathError, Segment};

use crate::{Error, Kind, Violation, Violations, builtin, integrations::pointer::escape_token};

pub fn path_error(status: StatusCode) -> Error {
    invalid_request(status, "The path parameters are not valid.")
}

// Rejection messages and sources can echo request data. Keep only the path of a JSON error.
pub fn json_error(error: JsonRejection) -> Error {
    let status = error.status();
    if status == StatusCode::PAYLOAD_TOO_LARGE {
        return Error::new(Kind::InvalidArgument, builtin::PAYLOAD_TOO_LARGE)
            .with_public_message("The request body is too large.");
    }

    let detail = match status {
        StatusCode::UNSUPPORTED_MEDIA_TYPE => "Expected a JSON content type.",
        StatusCode::UNPROCESSABLE_ENTITY => "The JSON body does not match the expected format.",
        _ => "The request body could not be read as JSON.",
    };

    let invalid = invalid_request(status, detail);
    if status == StatusCode::UNPROCESSABLE_ENTITY
        && let Some(pointer) = json_pointer(&error)
    {
        let mut violations = Violations::new();
        violations.push(Violation::new(pointer, "validation.type"));

        return invalid.with_violations(violations);
    }

    invalid
}

fn json_pointer(error: &JsonRejection) -> Option<String> {
    let cause = iter::successors(error.source(), |&source| source.source())
        .find_map(|source| source.downcast_ref::<PathError<serde_json::Error>>())?;

    let mut pointer = String::new();
    let mut segments = cause.path().iter().peekable();
    while let Some(segment) = segments.next() {
        let token = match segment {
            Segment::Seq { index } => index.to_string(),
            // A final variant can be a string value, as in `["Ok"]`, instead of an object key.
            Segment::Enum { .. } if segments.peek().is_none() => break,
            Segment::Map { key } | Segment::Enum { variant: key } => escape_token(key),
            Segment::Unknown => return None,
        };

        pointer.push('/');
        pointer.push_str(&token);
    }

    Some(pointer)
}

pub fn invalid_request(status: StatusCode, detail: &'static str) -> Error {
    if status.is_server_error() {
        // Only `Path` rejects a request this way, for a mistake in the route.
        return Error::msg("the type of `Path` does not match the parameters of the route")
            .with_status(status.as_u16());
    }

    Error::new(Kind::InvalidArgument, builtin::INVALID_REQUEST)
        .with_status(status.as_u16())
        .with_public_message(detail)
}
