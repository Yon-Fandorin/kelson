//! Classifies database errors and removes driver messages and row data from them.

use std::fmt::Display;

use sqlx::postgres::PgDatabaseError;
use tokio::time::error::Elapsed;

use super::schema::FORMAT;
use crate::{Error, Kind};

pub const IGNORED_SQL_ERROR: &str =
    "an earlier SQL error was ignored, propagate it or use ON CONFLICT or a savepoint";
pub const GRANTS: &str = "grant USAGE on the kelson_message schema \
                      and SELECT, INSERT, UPDATE, DELETE on its tables";

pub fn refused(message: impl Display) -> Error {
    Error::from_kind(Kind::FailedPrecondition).context(message)
}

pub fn state(error: &Error) -> Option<&str> {
    error
        .downcast_ref::<sqlx::Error>()?
        .as_database_error()?
        .try_downcast_ref::<PgDatabaseError>()
        .map(PgDatabaseError::code)
}

pub fn transient(error: &Error) -> bool {
    const RETRY: &[&str] = &[
        "25006", "25P03", "53100", "53200", "53300", "55P03", "57014", "57P01", "57P02", "57P03",
        "57P05", "58030",
    ];
    error.is::<Elapsed>()
        || matches!(
            error.downcast_ref::<sqlx::Error>(),
            Some(sqlx::Error::Io(_) | sqlx::Error::PoolTimedOut)
        )
        || state(error).is_some_and(|code| code.starts_with("08") || RETRY.contains(&code))
}

pub fn diagnostic(message: &str, code: Option<&str>) -> String {
    match code {
        Some(code) => format!("{message} (SQLSTATE {code})"),
        None => message.to_owned(),
    }
}

// Preserve kelson-error's SQLx classification without retaining driver messages or row data.
pub fn clean(error: Error) -> Error {
    let code = state(&error);
    let problem = |message| refused(diagnostic(message, code));

    match code {
        Some("42P01" | "3F000") => problem(&format!(
            "run PgStore::migrate to install journal format {FORMAT}"
        )),
        Some("42501") => problem(GRANTS),
        Some("25006") => problem("connect to a writable PostgreSQL primary"),
        Some("40P01" | "40001") => Error::from_kind(Kind::Unavailable).context(diagnostic(
            "PostgreSQL rolled back the transaction, retry the operation",
            code,
        )),
        _ if error.is::<Elapsed>() => {
            Error::from_kind(Kind::Unavailable).context("PostgreSQL journal timed out")
        },
        _ if transient(&error) => Error::from_kind(Kind::Unavailable)
            .context(diagnostic("PostgreSQL journal unavailable", code)),
        _ if error.is::<sqlx::Error>() => Error::from_kind(error.kind())
            .with_handler_retry(error.handler_retry())
            .context(diagnostic("PostgreSQL journal operation failed", code)),
        _ => error,
    }
}

#[cfg(test)]
mod tests;
