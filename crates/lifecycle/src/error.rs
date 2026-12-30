use std::{error::Error, fmt};

/// Reason a [`ConcurrencyLimit`](crate::ConcurrencyLimit) rejected work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum AdmitError {
    /// The service is starting or has permanently closed admission.
    Inactive,

    /// The service accepts work, but every slot under this limit is in use.
    AtCapacity,
}

impl fmt::Display for AdmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Inactive => f.write_str("the service is not accepting work"),
            Self::AtCapacity => f.write_str("all slots for this concurrency limit are in use"),
        }
    }
}

impl Error for AdmitError {}
