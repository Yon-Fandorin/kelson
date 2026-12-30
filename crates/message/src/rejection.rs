//! Structured reasons for operator failures.

use std::{borrow::Cow, error::Error as StdError, fmt};

use kelson_error::{Args, Code, CodeInfo, CodedError};

use crate::{CommandId, Error, Kind};

/// Why a queue operation could not change a delivery.
/// Inspect it with `rejection(&error)` before deciding whether to try again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Rejection {
    /// A live lease still protects a delivery.
    Running,

    /// The delivery is no longer dead.
    NotDead,

    /// The command's deadline has passed.
    Expired,

    /// No matching subscriber can handle the message.
    NoHandler,

    /// The delivery holds no blocked key.
    NotBlocked,

    /// A started delivery already holds this key.
    KeyHeld,

    /// Another attempt would overflow the counter.
    NoAttemptLeft,
}

/// Finds a queue rejection in a local error, as in `rejection(&error) == Some(Rejection::Running)`.
pub fn rejection(error: &Error) -> Option<Rejection> {
    error.downcast_ref::<Rejection>().copied()
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Running => "a delivery is running",
            Self::NotDead => "the delivery is not dead",
            Self::Expired => "the command expired",
            Self::NoHandler => "no matching subscriber",
            Self::NotBlocked => "the delivery holds no blocked key",
            Self::KeyHeld => "a started delivery holds the key",
            Self::NoAttemptLeft => "no attempt number remains",
        })
    }
}

impl StdError for Rejection {}

impl CodedError for Rejection {
    fn kind(&self) -> Kind {
        Kind::FailedPrecondition
    }

    fn code(&self) -> Code<'static> {
        self.kind().default_code()
    }

    fn args(&self) -> Args {
        Args::default()
    }

    fn public_message(&self) -> Option<Cow<'_, str>> {
        None
    }

    fn codes() -> &'static [CodeInfo] {
        &[]
    }
}

pub fn missing(group: &str, id: CommandId) -> Error {
    Error::from_kind(Kind::NotFound).context(format!(
        "no delivery for {id} in group {group}, check the ID, group and retention period"
    ))
}
