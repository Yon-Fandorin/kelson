//! Error formatting for logs and the terminal.

use std::{error::Error as StdError, fmt};

use super::Error;
#[cfg(any(feature = "sqlx", feature = "validator"))]
use crate::integrations;

/// `{}` prints the outermost context, or else the underlying error. `{:#}` prints every context
/// and every error in the source chain, separated by `: `. With `sqlx`, formatting the
/// cause chain of a database error shows only its category and code. [`Error::to_record`] and
/// [`Error::into_boxed_dyn_error`] retain the original database message.
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if f.alternate() {
            let lines: Vec<String> = self.lines().collect();

            return f.write_str(&lines.join(": "));
        }

        if let Some(context) = self.contexts().last() {
            return f.write_str(context);
        }

        #[cfg(feature = "sqlx")]
        if let Some(summary) = self.source_chain().find_map(integrations::sqlx::summary) {
            return f.write_str(&summary);
        }

        fmt::Display::fmt(&display_cause(self.as_ref()), f)
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if f.alternate() {
            return f
                .debug_struct("Error")
                .field("kind", &self.kind())
                .field("code", &self.code().as_str())
                .field("args", self.args())
                .field("contexts", &self.contexts())
                .field("causes", &self.log_causes())
                .finish();
        }

        let mut lines = self.lines();
        if let Some(first) = lines.next() {
            f.write_str(&first)?;
        }

        let rest: Vec<String> = lines.collect();
        if !rest.is_empty() {
            f.write_str("\n\nCaused by:")?;
            for (index, line) in rest.iter().enumerate() {
                write!(f, "\n    {index}: {line}")?;
            }
        }

        write!(f, "\n\ncode: {} ({})", self.code(), self.kind())
    }
}

impl Error {
    fn log_causes(&self) -> Vec<String> {
        let causes = self.source_chain();
        // SQLx wrappers can repeat driver messages. Inspect and format the same snapshot
        // because a third-party source() can change between calls.
        #[cfg(feature = "sqlx")]
        let causes = {
            let chain: Vec<_> = causes.collect();
            if let Some(summary) = chain.iter().copied().find_map(integrations::sqlx::summary) {
                return vec![summary];
            }

            chain.into_iter()
        };

        causes.map(cause_message).collect()
    }

    fn lines(&self) -> impl Iterator<Item = String> + '_ {
        self.contexts().iter().rev().cloned().chain(
            self.log_causes()
                .into_iter()
                .filter(|line| !line.is_empty()),
        )
    }
}

pub fn cause_message(cause: &(dyn StdError + 'static)) -> String {
    display_cause(cause).to_string()
}

// Returns the display of `cause` for logs and records. With the `validator` feature, a validation
// failure that the integration recognizes gets a summary. Other causes use their own `Display`.
fn display_cause(cause: &(dyn StdError + 'static)) -> impl fmt::Display {
    fmt::from_fn(move |f| {
        #[cfg(feature = "validator")]
        if let Some(summary) = integrations::validator::summary(cause) {
            return f.write_str(&summary);
        }

        fmt::Display::fmt(cause, f)
    })
}
