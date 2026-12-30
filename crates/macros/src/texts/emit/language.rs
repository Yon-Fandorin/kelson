//! Describes one language and emits optional attributes for its error messages.

use proc_macro2::TokenStream;
use quote::quote;

use crate::texts::{cldr::Rule, messages::Messages};

// What to embed of one language.
pub struct Language {
    pub tag: String,
    pub partial: bool,
    // The paths of its files from the package, with `/`.
    pub files: Vec<String>,
    // The messages outside `errors.ftl`, each with its `file:line`. Only the default language
    // lists them, since the others have no message that it lacks.
    pub checked_texts: Vec<(String, String)>,
    // The texts in the order of the variants.
    pub texts: Messages,
    // The values and attributes of the messages of `errors.ftl`, sorted by key and then
    // attribute.
    pub errors: Vec<ErrorText>,
    // The path from the package of `errors.ftl`, which need not exist.
    pub errors_file: String,
    pub decimal_plurals: bool,
    // The plural rule, if a message chooses by category while the program runs.
    pub rule: Option<Rule>,
}

pub struct ErrorText {
    pub key: String,
    pub attribute: Option<&'static str>,
    pub variables: Vec<String>,
    // The `file:line` of the key or of the attribute.
    pub place: String,
    // The message as `kelson_i18n` reads it.
    pub pattern: String,
}

// Returns the attribute of a message of `errors.ftl` as an `Option`.
pub fn optional(attribute: Option<&str>) -> TokenStream {
    match attribute {
        Some(attribute) => quote!(::core::option::Option::Some(#attribute)),
        None => quote!(::core::option::Option::None),
    }
}
