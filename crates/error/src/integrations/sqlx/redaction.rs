use std::{error::Error as StdError, sync::Arc};

use sqlx::error::DatabaseError;

use super::super::wrapped::{downcast, unwrap_io};

// Returns the category and code of a database error in `cause` for logs. The driver's message stays
// in the operator record.
pub fn summary(cause: &(dyn StdError + 'static)) -> Option<String> {
    let cause = unwrap_io(cause);
    let error = downcast::<sqlx::Error>(cause)
        .and_then(sqlx::Error::as_database_error)
        .or_else(|| downcast::<Box<dyn DatabaseError>>(cause).map(Box::as_ref))
        .or_else(|| downcast::<Arc<dyn DatabaseError>>(cause).map(Arc::as_ref))?;

    let kind = error.kind();

    Some(match error.code() {
        Some(code) => format!("database error: {kind:?} ({code})"),
        None => format!("database error: {kind:?}"),
    })
}
