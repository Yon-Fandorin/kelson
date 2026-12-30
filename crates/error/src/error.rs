//! The common error type.

mod classification;
mod display;
mod inner;
mod message;
mod record;
mod source;
mod value;

pub use self::{
    record::ErrorRecord,
    value::{Error, Result},
};
