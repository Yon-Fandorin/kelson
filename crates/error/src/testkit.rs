//! Checks registered codes, translations, error results and buffered HTTP problems in tests.

#![allow(clippy::panic, reason = "test assertions report failures by panicking")]

mod catalog;
mod code;
#[cfg(feature = "axum")]
mod problem;
mod unique;

#[cfg(feature = "axum")]
pub use self::problem::assert_problem;
#[doc(inline)]
pub use self::unique::assert_unique_codes;
pub use self::{
    catalog::{CatalogProblems, check_catalog},
    code::AssertCode,
};
#[doc(inline)]
pub use crate::{assert_catalog, assert_code, assert_unique_codes};
