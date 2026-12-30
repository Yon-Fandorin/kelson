//! The texts that `texts!` generates and their translations.

mod catalog;
mod commas;
mod generate;
mod macros;
mod parts;
mod pattern;
#[doc(hidden)]
mod plural;
mod render;
mod shown;
#[doc(hidden)]
mod translations;
mod values;

pub use self::{
    catalog::{ErrorText, ErrorTexts, Texts, languages, texts},
    parts::Part,
    plural::Operands,
    render::{Field, Localize, fixed, localize, localize_parts},
    translations::{Translation, Translations, translations},
    values::{IntoField, NoField, Overflow, field},
};
