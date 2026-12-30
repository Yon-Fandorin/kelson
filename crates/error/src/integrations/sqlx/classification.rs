use std::error::Error as StdError;

use sqlx::error::ErrorKind;

use super::super::wrapped::downcast;
use crate::{Kind, Retry};

// Returns the kind of a SQLx error, also one in a `Box` or `Arc`, and, where the kind's default
// does not fit, whether a message handler retries it. Only the classification reaches the client.
// The source retains the database details.
pub fn classify(cause: &(dyn StdError + 'static)) -> Option<(Kind, Option<Retry>)> {
    let kind = match downcast::<sqlx::Error>(cause)? {
        sqlx::Error::RowNotFound => Kind::NotFound,
        sqlx::Error::Database(database) => match database.kind() {
            ErrorKind::UniqueViolation => Kind::AlreadyExists,
            ErrorKind::ForeignKeyViolation | ErrorKind::ExclusionViolation => {
                Kind::FailedPrecondition
            },
            // The application tried to write a row that its own schema refuses. That is a bug in
            // the application, and writing the same row again fails the same way.
            ErrorKind::NotNullViolation | ErrorKind::CheckViolation => {
                return Some((Kind::Internal, Some(Retry::Never)));
            },
            _ => match database.code().as_deref() {
                // A serialization failure or deadlock calls for retrying the whole transaction.
                Some("40001" | "40P01") => Kind::Aborted,
                // PostgreSQL reports a wrong number of bound values this way.
                Some("08P01") => Kind::Internal,
                // The server is shutting down, has crashed or cannot accept connections yet.
                Some("57P01" | "57P02" | "57P03") => Kind::Unavailable,
                // Classes 08 and 53 cover connection failures and insufficient resources.
                // SQLSTATEs have five characters. SQLite codes have at most four digits.
                Some(s) if s.len() == 5 && (s.starts_with("08") || s.starts_with("53")) => {
                    Kind::Unavailable
                },
                _ => Kind::Internal,
            },
        },
        sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed | sqlx::Error::Io(_) => {
            Kind::Unavailable
        },
        _ => Kind::Internal,
    };

    Some((kind, None))
}
