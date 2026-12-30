//! Checks and models an error type: its variants, fields, and options.

mod diagnostics;
mod field;
mod options;
mod parse;
mod types;
mod validation;

pub use self::{
    field::{Field, FieldOption},
    types::{Model, Normal, Spec, Style, Variant},
};
