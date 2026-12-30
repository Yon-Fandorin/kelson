//! Asserts the code of a failed result.

use crate::{Code, CodedError, Error};

/// Asserts that a result failed with the given code. It works on a `kelson_error::Result` and on
/// any `Result` whose error implements [`CodedError`], registered or not. For domain errors the
/// assertion uses [`CodedError::code`] even if the type defines its own `code` method.
///
/// ```
/// use kelson_error::{Error, Kind, assert_code};
///
/// let result: kelson_error::Result<()> = Err(Error::new(Kind::NotFound, "order.not_found"));
/// assert_code!(result, "order.not_found");
/// assert_code!(result.as_ref(), "order.not_found");
/// ```
#[macro_export]
macro_rules! assert_code {
    ($result:expr, $code:expr $(,)?) => {
        match &$result {
            ::core::result::Result::Ok(_) => {
                ::core::panic!("expected an error with code `{}`, got Ok", $code)
            },
            ::core::result::Result::Err(__kelson_error) => {
                // Method lookup dereferences borrowed errors from Result::as_ref().
                use $crate::testkit::AssertCode as _;
                ::core::assert_eq!(
                    __kelson_error.__kelson_assertion_code(),
                    $code,
                    "unexpected error: {}",
                    __kelson_error
                );
            },
        }
    };
}

// The code for `assert_code!` even when a domain error has its own `code` method.
#[doc(hidden)]
pub trait AssertCode {
    fn __kelson_assertion_code(&self) -> Code<'static>;
}

impl AssertCode for Error {
    fn __kelson_assertion_code(&self) -> Code<'static> {
        Error::code(self)
    }
}

impl<E: CodedError> AssertCode for E {
    fn __kelson_assertion_code(&self) -> Code<'static> {
        CodedError::code(self)
    }
}
