//! The log event each transport emits for an error it returns.

use tracing::Level;

use super::{Rendered, capped::Capped};
use crate::{Error, Kind};

impl Error {
    /// Emits a `kelson::error` tracing event with `error.code`, `error.kind`, and `transport`.
    /// The OpenTelemetry `error.type` field carries the same code.
    /// The axum adapter calls this once per error response. Other transports can call it
    /// with the rendered error they send.
    ///
    /// The message is the `{:#}` text of the error. A text longer than 8 KiB is cut
    /// there, on a character boundary, and ends with ` (truncated)`.
    /// The 8 KiB limit applies to the emitted text before the suffix, and formatting
    /// the contexts and causes can use more memory.
    pub fn report(&self, transport: &str, rendered: &Rendered) {
        let code = rendered.code.as_str();
        let kind = rendered.kind.as_str();

        macro_rules! emit {
            ($level:expr) => {
                tracing::event!(
                    target: "kelson::error",
                    $level,
                    {
                        error.code = code,
                        error.type = code,
                        error.kind = kind,
                        transport = transport,
                    },
                    "{}",
                    Capped(self)
                )
            };
        }

        match rendered.kind {
            Kind::Internal => emit!(Level::ERROR),
            Kind::Unimplemented | Kind::Unavailable | Kind::DeadlineExceeded => emit!(Level::WARN),
            // These are the client's own mistakes. Logging them at debug keeps bad requests from
            // filling the error log.
            _ => emit!(Level::DEBUG),
        }
    }
}
