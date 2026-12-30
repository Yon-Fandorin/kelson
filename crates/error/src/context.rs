//! Adding context to results and options.

use std::fmt;

use crate::Error;

/// Context for logs and terminal output, like `anyhow::Context`.
///
/// It works on any `Result` whose error converts into [`Error`](struct@Error), and on `Option`. The
/// kind, code, and public message do not change; `None` becomes an internal error. Context appears
/// in `Display` and [`Error::to_record`] but never in HTTP or JSON-RPC responses.
///
/// ```
/// use kelson_error::Context;
///
/// fn read(path: &str, contents: std::io::Result<String>) -> kelson_error::Result<String> {
///     let text = contents.with_context(|| format!("reading {path}"))?;
///     let first = text.lines().next().context("the file is empty")?;
///     Ok(first.to_owned())
/// }
///
/// let missing = std::io::Error::from(std::io::ErrorKind::NotFound);
/// let error = read("orders.txt", Err(missing)).unwrap_err();
/// assert_eq!(error.to_string(), "reading orders.txt");
/// ```
pub trait Context<T>: private::Sealed {
    /// Adds `context` to the error.
    ///
    /// # Errors
    ///
    /// Returns the converted error with the context added, or, for `None`, an internal error whose
    /// log message is the context.
    fn context<C: fmt::Display>(self, context: C) -> Result<T, Error>;

    /// Adds the context `f` returns. `f` runs only on failure.
    ///
    /// # Errors
    ///
    /// Returns the converted error with the context added, or, for `None`, an internal error whose
    /// log message is the context.
    fn with_context<C: fmt::Display, F: FnOnce() -> C>(self, f: F) -> Result<T, Error>;
}

impl<T, E: Into<Error>> private::Sealed for Result<T, E> {}

impl<T, E: Into<Error>> Context<T> for Result<T, E> {
    fn context<C: fmt::Display>(self, context: C) -> Result<T, Error> {
        self.map_err(|error| error.into().context(context))
    }

    fn with_context<C: fmt::Display, F: FnOnce() -> C>(self, f: F) -> Result<T, Error> {
        self.map_err(|error| error.into().context(f()))
    }
}

impl<T> private::Sealed for Option<T> {}

impl<T> Context<T> for Option<T> {
    fn context<C: fmt::Display>(self, context: C) -> Result<T, Error> {
        self.ok_or_else(|| Error::msg(context))
    }

    fn with_context<C: fmt::Display, F: FnOnce() -> C>(self, f: F) -> Result<T, Error> {
        self.ok_or_else(|| Error::msg(f()))
    }
}

mod private {
    pub trait Sealed {}
}
