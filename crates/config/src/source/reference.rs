//! The `${ }` references in setting strings: their forms and what replaces them.

mod expand;
mod file;
mod rejection;
mod scan;

pub use self::{expand::References, rejection::Rejection, scan::is_single};
