//! kelson's own error codes.
//!
//! Every code here starts with `kelson.`, a prefix reserved for kelson. Errors that have only a
//! kind use [`Kind::default_code`](crate::Kind::default_code), such as `kelson.not_found`.
//!
//! The constants are [`Code`] values, like those that `#[derive(Error)]` generates, so
//! one `match` can name both.
//!
//! ```
//! use kelson_error::{Code, Error, Kind, builtin};
//!
//! // An application's code, like a derived `OrderError::NOT_FOUND`.
//! const ORDER_NOT_FOUND: Code<'static> = Code::new("order.not_found");
//! // A method call is not a pattern, so a fallback code needs a constant of its own.
//! const NOT_FOUND: Code<'static> = Kind::NotFound.default_code();
//!
//! fn advice(error: &Error) -> &'static str {
//!     match error.code() {
//!         ORDER_NOT_FOUND | NOT_FOUND => "check the ID",
//!         builtin::DRAINING => "try again later",
//!         _ => "report the error",
//!     }
//! }
//!
//! assert_eq!(advice(&Error::new(Kind::NotFound, ORDER_NOT_FOUND)), "check the ID");
//! assert_eq!(advice(&Error::from_kind(Kind::NotFound)), "check the ID");
//! assert_eq!(advice(&Error::new(Kind::Unavailable, builtin::DRAINING)), "try again later");
//! assert_eq!(advice(&Error::msg("disk full")), "report the error");
//! ```

use crate::{Code, CodeInfo, Kind};

/// Malformed JSON, a method the route does not allow (HTTP 405), a body of the wrong content
/// type (HTTP 415) or shape (HTTP 422), or a path or query that does not parse.
/// On HTTP 422, the `Json` extractor uses `validation.type` in `errors[].code` when it
/// can report a JSON Pointer.
pub const INVALID_REQUEST: Code<'static> = Code::new("kelson.invalid_request");

/// Well-formed input whose values break a rule. Convert [`crate::Violations`] to
/// include field errors.
pub const VALIDATION_FAILED: Code<'static> = Code::new("kelson.validation_failed");

/// A body over the size limit (HTTP 413).
pub const PAYLOAD_TOO_LARGE: Code<'static> = Code::new("kelson.payload_too_large");

/// Authentication failed.
pub const UNAUTHENTICATED: Code<'static> = Code::new("kelson.unauthenticated");

/// A rate limit was hit. Set a retry hint with [`crate::Error::with_retry_after`].
pub const RATE_LIMITED: Code<'static> = Code::new("kelson.rate_limited");

/// The server is shutting down. Set a retry hint with [`crate::Error::with_retry_after`].
pub const DRAINING: Code<'static> = Code::new("kelson.draining");

/// The deadline passed.
pub const TIMEOUT: Code<'static> = Code::new("kelson.timeout");

/// The caller cancelled.
pub const CANCELLED: Code<'static> = Code::new("kelson.cancelled");

/// An unclassified error or a message created with [`crate::Error::msg`].
pub const INTERNAL: Code<'static> = Code::new("kelson.internal");

/// kelson's own codes, including one fallback code per kind.
pub const CODES: &[CodeInfo] = &[
    info(
        INVALID_REQUEST,
        Kind::InvalidArgument,
        "the request is malformed",
    ),
    info(
        VALIDATION_FAILED,
        Kind::InvalidArgument,
        "one or more fields are not valid",
    )
    .with_public_message("One or more fields are not valid.")
    .with_arg_names(&["count"]),
    info(
        PAYLOAD_TOO_LARGE,
        Kind::InvalidArgument,
        "the payload is too large",
    )
    .with_status(413),
    info(
        UNAUTHENTICATED,
        Kind::Unauthenticated,
        "authentication is required",
    ),
    info(RATE_LIMITED, Kind::ResourceExhausted, "too many requests"),
    info(DRAINING, Kind::Unavailable, "the server is shutting down"),
    info(TIMEOUT, Kind::DeadlineExceeded, "the operation timed out"),
    info(CANCELLED, Kind::Cancelled, "the operation was cancelled"),
    info(INTERNAL, Kind::Internal, "an internal error occurred"),
    fallback(Kind::InvalidArgument, "the request is not valid"),
    fallback(Kind::FailedPrecondition, "the state does not allow this"),
    fallback(Kind::PermissionDenied, "permission denied"),
    fallback(Kind::NotFound, "not found"),
    fallback(Kind::AlreadyExists, "already exists"),
    fallback(
        Kind::Aborted,
        "the operation conflicted with another change",
    ),
    fallback(Kind::ResourceExhausted, "a resource ran out"),
    fallback(Kind::Unimplemented, "not supported"),
    fallback(Kind::Unavailable, "temporarily unavailable"),
    fallback(Kind::DeadlineExceeded, "the deadline passed"),
];

// Returns a built-in entry without a public message. Clients see the kind's common message unless
// a translation exists.
const fn info(code: Code<'static>, kind: Kind, message: &'static str) -> CodeInfo {
    let mut info = CodeInfo::new(code.as_str(), kind, message);
    info.public_message = None;

    info
}

// Returns the fallback entry of `kind`, whose code is `Kind::default_code`.
const fn fallback(kind: Kind, message: &'static str) -> CodeInfo {
    info(kind.default_code(), kind, message)
}
