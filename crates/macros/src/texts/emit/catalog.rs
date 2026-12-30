//! Generates the `Module` type and the translation data that `assert_catalog!` checks.

use proc_macro2::TokenStream;
use quote::quote;

use super::{
    language::{ErrorText, Language, optional},
    lints::allowed_lints,
};
use crate::texts::input::Input;

// Returns the type that identifies this module in the return type of `all`. Using `Text` there
// would make rustc warn about unused variants even when the program uses no texts from the
// module. Keeping the check data separate lets programs that skip the check omit it.
pub fn module(input: &Input, languages: &[Language]) -> TokenStream {
    let krate = &input.krate;
    let doc = format!(
        "Stands for `{}` in the type of [`all`].",
        input.directory.value()
    );
    let checked = languages.iter().map(|language| source(krate, language));
    let allowed = allowed_lints();

    quote! {
        #[doc = #doc]
        #[derive(Debug)]
        #allowed
        pub enum Module {}

        #allowed
        impl #krate::__private::Checked for Module {
            const SOURCES: &'static [#krate::__private::Source] = &[#(#checked),*];
        }
    }
}

// Returns what `assert_catalog!` checks of one language.
fn source(krate: &syn::Path, language: &Language) -> TokenStream {
    let tag = &language.tag;
    let partial = language.partial;
    let texts = language
        .checked_texts
        .iter()
        .map(|(key, place)| quote!((#key, #place)));
    let errors = language.errors.iter().map(|error| {
        let ErrorText {
            key,
            attribute,
            variables,
            place,
            pattern: _,
        } = error;
        let attribute = optional(*attribute);

        quote! {
            #krate::__private::ErrorSource {
                key: #key,
                attribute: #attribute,
                variables: &[#(#variables),*],
                place: #place,
            }
        }
    });
    let errors_file = &language.errors_file;

    quote! {
        #krate::__private::Source {
            tag: #tag,
            partial: #partial,
            texts: &[#(#texts),*],
            errors: &[#(#errors),*],
            errors_file: #errors_file,
        }
    }
}
