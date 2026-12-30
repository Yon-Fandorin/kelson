//! Decodes a merged value while tracking ignored keys. A field also reads the text of one whole
//! reference or of an unquoted variable as the type that it asks for.

mod access;
mod deserializer;
mod error;

pub use self::{access::value, error::decoding_failure};
