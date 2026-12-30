//! The `ensure!` macro.

/// Returns early with an error if a condition does not hold, like `anyhow::ensure!`.
///
/// The error converts with `Into`, so it can be a domain error or an
/// [`Error`](struct@crate::Error).
///
/// ```
/// use kelson_error::{Error, Kind};
///
/// fn check(qty: u32) -> kelson_error::Result<()> {
///     kelson_error::ensure!(qty <= 99, Error::new(Kind::InvalidArgument, "order.qty_too_large"));
///     Ok(())
/// }
/// assert!(check(99).is_ok());
/// assert_eq!(check(100).unwrap_err().code(), "order.qty_too_large");
/// ```
#[macro_export]
macro_rules! ensure {
    ($condition:expr, $error:expr $(,)?) => {
        if !$condition {
            return ::core::result::Result::Err(::core::convert::Into::into($error));
        }
    };
}
