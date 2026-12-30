//! A database error with a configurable category and SQLSTATE.

use std::{borrow::Cow, error::Error as StdError, fmt};

use sqlx::error::{DatabaseError, ErrorKind};

#[derive(Debug)]
pub struct Failed(pub fn() -> ErrorKind, pub Option<&'static str>);

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl StdError for Failed {}

impl DatabaseError for Failed {
    fn message(&self) -> &str {
        "duplicate entry for private@example.com"
    }

    fn code(&self) -> Option<Cow<'_, str>> {
        self.1.map(Cow::Borrowed)
    }

    fn kind(&self) -> ErrorKind {
        (self.0)()
    }

    fn as_error(&self) -> &(dyn StdError + Send + Sync + 'static) {
        self
    }

    fn as_error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static) {
        self
    }

    fn into_error(self: Box<Self>) -> Box<dyn StdError + Send + Sync + 'static> {
        self
    }
}
