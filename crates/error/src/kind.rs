//! Error kinds and their defaults.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Code, Retry};

/// What kind of failure an error is.
///
/// The kinds follow the standard gRPC status codes (`google.rpc.Code`). A kind determines the
/// default HTTP status, JSON-RPC error code, handler retry policy and log level. It also
/// guides callers deciding whether to retry. `OutOfRange` is merged into [`Kind::InvalidArgument`],
/// and `Unknown` and `DataLoss` are merged into [`Kind::Internal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(
    feature = "utoipa",
    schema(as = KelsonErrorKind, description = "The kind of failure.")
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Kind {
    /// The request is malformed or a value is out of range.
    InvalidArgument,
    /// The system is not in the state the operation needs.
    FailedPrecondition,
    /// The caller is not authenticated.
    Unauthenticated,
    /// The caller may not perform the operation.
    PermissionDenied,
    /// The target does not exist.
    NotFound,
    /// The target already exists.
    AlreadyExists,
    /// The operation conflicted with a concurrent change.
    Aborted,
    /// A quota or rate limit ran out.
    ResourceExhausted,
    /// The caller cancelled the operation.
    Cancelled,
    /// The operation or method is not implemented.
    Unimplemented,
    /// An unexpected failure. Client responses hide the cause. Logs and error
    /// records can include it, even when exported to another system.
    Internal,
    /// A temporary failure; the same request may succeed later.
    Unavailable,
    /// The deadline passed before the operation finished.
    DeadlineExceeded,
}

impl Kind {
    /// Every kind once, in declaration order.
    ///
    /// The length can change as new kinds are added. Use
    /// `Kind::ALL.iter().copied()` to iterate over `Kind` values.
    pub const ALL: &'static [Self] = &[
        Self::InvalidArgument,
        Self::FailedPrecondition,
        Self::Unauthenticated,
        Self::PermissionDenied,
        Self::NotFound,
        Self::AlreadyExists,
        Self::Aborted,
        Self::ResourceExhausted,
        Self::Cancelled,
        Self::Unimplemented,
        Self::Internal,
        Self::Unavailable,
        Self::DeadlineExceeded,
    ];

    /// Returns the `snake_case` name used in responses and logs, such as `not_found`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArgument => "invalid_argument",
            Self::FailedPrecondition => "failed_precondition",
            Self::Unauthenticated => "unauthenticated",
            Self::PermissionDenied => "permission_denied",
            Self::NotFound => "not_found",
            Self::AlreadyExists => "already_exists",
            Self::Aborted => "aborted",
            Self::ResourceExhausted => "resource_exhausted",
            Self::Cancelled => "cancelled",
            Self::Unimplemented => "unimplemented",
            Self::Internal => "internal",
            Self::Unavailable => "unavailable",
            Self::DeadlineExceeded => "deadline_exceeded",
        }
    }

    /// Returns the HTTP status from the standard `google.rpc.Code` mapping.
    #[must_use]
    pub const fn http_status(self) -> u16 {
        match self {
            Self::InvalidArgument | Self::FailedPrecondition => 400,
            Self::Unauthenticated => 401,
            Self::PermissionDenied => 403,
            Self::NotFound => 404,
            Self::AlreadyExists | Self::Aborted => 409,
            Self::ResourceExhausted => 429,
            Self::Cancelled => 499,
            Self::Unimplemented => 501,
            Self::Internal => 500,
            Self::Unavailable => 503,
            Self::DeadlineExceeded => 504,
        }
    }

    /// Returns the gRPC status code number for this kind.
    ///
    /// Kelson uses the same number for JSON-RPC application errors.
    ///
    /// ```
    /// use kelson_error::Kind;
    ///
    /// let code: i32 = Kind::NotFound.grpc_code();
    /// assert_eq!(code, 5);
    /// ```
    #[must_use]
    pub const fn grpc_code(self) -> i32 {
        match self {
            Self::InvalidArgument => 3,
            Self::FailedPrecondition => 9,
            Self::Unauthenticated => 16,
            Self::PermissionDenied => 7,
            Self::NotFound => 5,
            Self::AlreadyExists => 6,
            Self::Aborted => 10,
            Self::ResourceExhausted => 8,
            Self::Cancelled => 1,
            Self::Unimplemented => 12,
            Self::Internal => 13,
            Self::Unavailable => 14,
            Self::DeadlineExceeded => 4,
        }
    }

    /// Returns whether a message handler retries this kind by default.
    ///
    /// Handlers also retry [`Kind::Internal`] because a driver can report a temporary failure
    /// without a recognized error code. A real bug ends up dead after the last attempt, where
    /// an operator sees it.
    #[must_use]
    pub const fn handler_retry(self) -> Retry {
        match self {
            Self::Aborted
            | Self::ResourceExhausted
            | Self::Internal
            | Self::Unavailable
            | Self::DeadlineExceeded => Retry::Backoff,
            _ => Retry::Never,
        }
    }

    /// Recommends a retry only for [`Kind::Unavailable`], following Google AIP-194.
    /// Kelson clients do not retry calls automatically. Before repeating a call,
    /// check whether the original request may already have taken effect.
    #[must_use]
    pub const fn client_retry(self) -> bool {
        matches!(self, Self::Unavailable)
    }

    /// Returns a sentence shared by every error of this kind. It replaces the detail of
    /// [`Kind::Internal`] errors and of errors that have no public message.
    #[must_use]
    pub const fn default_message(self) -> &'static str {
        match self {
            Self::InvalidArgument => "The request is not valid.",
            Self::FailedPrecondition => "The operation cannot be performed in the current state.",
            Self::Unauthenticated => "Authentication is required.",
            Self::PermissionDenied => "You do not have permission to perform this operation.",
            Self::NotFound => "The requested resource was not found.",
            Self::AlreadyExists => "The resource already exists.",
            Self::Aborted => "The operation conflicted with another change. Try again.",
            Self::ResourceExhausted => "Too many requests. Try again later.",
            Self::Cancelled => "The operation was cancelled.",
            Self::Unimplemented => "The operation is not supported.",
            Self::Internal => "An internal error occurred.",
            Self::Unavailable => "The service is temporarily unavailable. Try again later.",
            Self::DeadlineExceeded => "The operation timed out.",
        }
    }

    /// Returns the code used when an error has only a kind, such as `kelson.not_found`.
    #[must_use]
    pub const fn default_code(self) -> Code<'static> {
        Code::new(match self {
            Self::InvalidArgument => "kelson.invalid_argument",
            Self::FailedPrecondition => "kelson.failed_precondition",
            Self::Unauthenticated => "kelson.unauthenticated",
            Self::PermissionDenied => "kelson.permission_denied",
            Self::NotFound => "kelson.not_found",
            Self::AlreadyExists => "kelson.already_exists",
            Self::Aborted => "kelson.aborted",
            Self::ResourceExhausted => "kelson.resource_exhausted",
            Self::Cancelled => "kelson.cancelled",
            Self::Unimplemented => "kelson.unimplemented",
            Self::Internal => "kelson.internal",
            Self::Unavailable => "kelson.unavailable",
            Self::DeadlineExceeded => "kelson.deadline_exceeded",
        })
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
