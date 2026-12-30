use std::{error, fmt, io};

use kelson_lifecycle::TimeOverflow;
use thiserror::Error;
use tokio::task::JoinError;

use crate::{StartupError, telemetry};

/// Preparation, service and background tasks report errors of this type.
pub type TaskError = Box<dyn error::Error + Send + Sync>;

/// Startup, task or shutdown failure.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum RunError {
    /// The OS could not register a signal listener.
    #[error("failed to register shutdown signals: {0}")]
    Signal(#[source] io::Error),

    /// Configuration or telemetry initialization failed.
    #[error(transparent)]
    Startup(#[from] StartupError),

    /// A Tokio task panicked or was cancelled.
    #[error("application task failed to join")]
    Join(#[source] JoinError),

    /// A preparation, service or background task returned an error.
    #[error("application task failed: {0}")]
    Task(#[source] TaskError),

    /// A shutdown or grace-period deadline is past the range of the clock.
    #[error(transparent)]
    Clock(#[from] TimeOverflow),

    /// The drain budget elapsed before the last permit was released.
    #[error("shutdown deadline elapsed")]
    TimedOut,

    /// The total shutdown budget expired with work still pending.
    #[error("total shutdown budget exhausted")]
    ShutdownDeadline,

    /// The supervisor could not confirm task termination after cancellation and abort.
    #[error("could not confirm task termination")]
    Unreaped,

    /// A provider failed to flush or stop.
    #[error("telemetry shutdown failed: {0}")]
    Flush(#[source] telemetry::Error),

    /// Two or more failures in the order the supervisor observed them.
    #[error("{}", failures(.0))]
    Multiple(Vec<RunError>),

    /// A second shutdown signal arrived. The binary can exit immediately.
    #[error("forced shutdown requested")]
    Forced,
}

fn failures(errors: &[RunError]) -> impl fmt::Display {
    fmt::from_fn(move |f| {
        for (index, error) in errors.iter().enumerate() {
            if index != 0 {
                f.write_str(", followed by ")?;
            }

            write!(f, "{error}")?;
        }

        Ok(())
    })
}
