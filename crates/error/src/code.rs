//! Machine-readable error codes.

mod info;
mod value;

pub use self::{
    info::CodeInfo,
    value::{Code, is_valid_code},
};
