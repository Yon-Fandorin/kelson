//! One language: its files parsed and indexed by name.

mod entries;
mod index;
mod parse;
mod syntax_error;
mod written;

pub use self::{
    entries::{Target, Translation},
    parse::parse,
};
