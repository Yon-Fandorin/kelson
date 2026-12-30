//! These items are outside the public API. The code that `texts!`, `t!` and `t_parts!` generate
//! uses them, as do `kelson-error` and `kelson-http`.

#[cfg(feature = "texts")]
pub use std::{string::String, sync::LazyLock};

#[cfg(feature = "texts")]
pub use crate::texts::{
    ErrorText, ErrorTexts, Field, IntoField, NoField, Operands, Overflow, Translation,
    Translations, field, fixed, languages, localize, localize_parts, texts, translations,
};
pub use crate::{
    language::stand_ins,
    languages::english,
    request::{current_language, read_language, request_language},
    sources::{Checked, ErrorSource, Source, Sources},
};
