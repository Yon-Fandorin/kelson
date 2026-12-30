//! Classifies SQLite storage failures and reports journal errors.

use rusqlite::ErrorCode;

use crate::{Error, Kind};

pub fn refused(reason: &str) -> Error {
    Error::from_kind(Kind::FailedPrecondition).context(reason)
}

pub fn unavailable(reason: &str) -> Error {
    Error::from_kind(Kind::Unavailable).context(reason)
}

pub fn sqlite_code(error: &Error) -> Option<ErrorCode> {
    error.downcast_ref::<rusqlite::Error>()?.sqlite_error_code()
}

// Another connection holds the lock that the statement needs.
pub fn locked(error: &Error) -> bool {
    matches!(
        sqlite_code(error),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

pub fn storage_failure(error: &Error) -> bool {
    matches!(
        sqlite_code(error),
        Some(
            ErrorCode::SystemIoFailure
                | ErrorCode::DiskFull
                | ErrorCode::CannotOpen
                | ErrorCode::DatabaseBusy
                | ErrorCode::DatabaseLocked
                | ErrorCode::ReadOnly
        )
    )
}
