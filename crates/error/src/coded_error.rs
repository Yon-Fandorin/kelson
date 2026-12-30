//! The `CodedError` trait.

use std::{borrow::Cow, error::Error as StdError, time::Duration};

use crate::{Args, Code, CodeInfo, Kind, Retry, Violations};

/// An error that carries a stable code and a kind.
///
/// `#[derive(Error)]` implements this trait. To give an existing error type (for example one
/// that uses thiserror) a code, implement it by hand and put `#[register_error]` on the `impl`
/// block so that `?` can find the implementation. That gives the existing type itself a code; to
/// keep it internal to your app, leave it as it is and convert it into a derived error with
/// `#[from]` or a `From` implementation. The example uses the attribute to register `Busy`'s
/// manual implementation and converts a `Busy` value to `Error` with `into()`.
///
/// ```
/// # #[cfg(feature = "derive")] fn main() {
/// use std::fmt;
/// use kelson_error::{Args, Code, CodeInfo, CodedError, Kind, register_error};
///
/// #[derive(Debug)]
/// struct Busy;
/// impl fmt::Display for Busy {
///     fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("busy") }
/// }
/// impl std::error::Error for Busy {}
///
/// #[register_error]
/// impl CodedError for Busy {
///     fn code(&self) -> Code<'static> { Code::new("worker.busy") }
///     fn kind(&self) -> Kind { Kind::Unavailable }
///     fn args(&self) -> Args { Args::new() }
///     fn public_message(&self) -> Option<std::borrow::Cow<'_, str>> { Some("busy".into()) }
///     fn codes() -> &'static [CodeInfo] {
///         const CODES: &[CodeInfo] = &[CodeInfo::new("worker.busy", Kind::Unavailable, "busy")];
///         CODES
///     }
/// }
///
/// let error: kelson_error::Error = Busy.into();
/// assert_eq!(error.code(), "worker.busy");
/// # }
/// # #[cfg(not(feature = "derive"))] fn main() {}
/// ```
///
/// An `impl` block that declares generic parameters, such as `impl<T> CodedError for Failure<T>`,
/// cannot be registered. Convert its values with [`Error::from_coded`](crate::Error::from_coded).
/// A concrete implementation such as `impl CodedError for Failure<u8>` can be registered.
pub trait CodedError: StdError + Send + Sync + 'static {
    /// Returns the machine-readable code.
    fn code(&self) -> Code<'static>;

    /// Returns the kind.
    fn kind(&self) -> Kind;

    /// Returns the values exposed to translations and clients. [`Kind::Internal`] errors expose
    /// none.
    fn args(&self) -> Args;

    /// Returns the text used when no translation exists. `None` means the kind's common message.
    fn public_message(&self) -> Option<Cow<'_, str>>;

    /// Returns how to fix the problem, if known.
    fn help(&self) -> Option<Cow<'_, str>> {
        None
    }

    /// Returns field violations, for validation errors.
    fn violations(&self) -> Option<&Violations> {
        None
    }

    /// Returns when the client may try again.
    fn retry_after(&self) -> Option<Duration> {
        None
    }

    /// Returns whether a message handler retries this error.
    fn handler_retry(&self) -> Retry {
        self.kind().handler_retry()
    }

    /// Returns the HTTP status. [`Error`](struct@crate::Error) uses the kind's status instead of a
    /// value outside 400 to 599.
    fn status(&self) -> u16 {
        self.kind().http_status()
    }

    /// Returns every code this type produces itself. `transparent` variants are not listed: their
    /// inner types list their own codes, and the code list document and the uniqueness check
    /// collect every registered type.
    fn codes() -> &'static [CodeInfo]
    where
        Self: Sized;
}
