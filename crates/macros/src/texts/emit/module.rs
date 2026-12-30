//! Generates the translation functions and assembles the output of `texts!`.

use proc_macro2::TokenStream;
use quote::quote;

use super::{
    catalog, fixed,
    language::{ErrorText, Language, optional},
    lints::allowed_lints,
    text,
};
use crate::texts::{input::Input, variants::Variant};

pub fn emit(input: &Input, variants: &[Variant], languages: &[Language]) -> TokenStream {
    let krate = &input.krate;
    let directory = input.directory.value();
    let errors = languages
        .iter()
        .map(|language| error_texts(krate, language));
    let translations = languages
        .iter()
        .map(|language| translation(krate, language));
    // `include_str!` makes Cargo rebuild the crate when a file changes.
    let tracked = languages
        .iter()
        .flat_map(|language| &language.files)
        .map(|path| tracked(path));

    let all_doc = format!("Returns the translations of `{directory}`.");
    let languages_doc =
        format!("Returns the languages of `{directory}`. The first one is the default.");
    let allowed = allowed_lints();
    let text_enum = text::text_enum(input, variants);
    let localize_impl = text::localize_impl(input, variants);
    let fixed = input
        .fixed
        .then(|| fixed::fixed_type(input, variants, languages));
    let module = catalog::module(input, languages);

    quote! {
        #[doc = #all_doc]
        #[must_use]
        // Only the functions that the app calls matter, unlike its unused texts.
        #[allow(dead_code)]
        #allowed
        pub fn all() -> &'static #krate::Texts<Module> {
            const ERRORS: &[#krate::__private::ErrorTexts] = &[#(#errors),*];
            static TEXTS: #krate::__private::LazyLock<#krate::Texts<Module>> =
                #krate::__private::LazyLock::new(|| {
                    #krate::__private::texts(__translations(), ERRORS)
                });

            &TEXTS
        }

        #[doc = #languages_doc]
        #[must_use]
        #[allow(dead_code)]
        #allowed
        pub fn languages() -> #krate::Languages {
            __translations().languages()
        }

        // Keeping this separate from `all` lets text-only apps omit the error messages.
        #allowed
        fn __translations() -> &'static #krate::__private::Translations {
            #(#tracked)*
            const TRANSLATIONS: &[#krate::__private::Translation] = &[#(#translations),*];
            static LISTED: #krate::__private::LazyLock<#krate::__private::Translations> =
                #krate::__private::LazyLock::new(|| {
                    #krate::__private::translations(TRANSLATIONS)
                });

            &LISTED
        }

        #text_enum
        #localize_impl
        #fixed
        #module
    }
}

// Returns the texts of one language.
fn translation(krate: &syn::Path, language: &Language) -> TokenStream {
    let tag = &language.tag;
    let text = &language.texts.text;
    let starts = &language.texts.starts;
    let plural = language.rule.as_ref().map_or_else(
        || quote!(::core::option::Option::None),
        |rule| {
            let function = rule.function(krate);

            quote!(::core::option::Option::Some(#function))
        },
    );

    quote! {
        #krate::__private::Translation {
            tag: #tag,
            text: #text,
            starts: &[#(#starts),*],
            plural: #plural,
        }
    }
}

// Returns the messages of the errors of one language.
fn error_texts(krate: &syn::Path, language: &Language) -> TokenStream {
    let messages = language.errors.iter().map(|error| {
        let ErrorText {
            key,
            attribute,
            variables,
            place: _,
            pattern,
        } = error;
        let attribute = optional(*attribute);

        quote! {
            #krate::__private::ErrorText {
                key: #key,
                attribute: #attribute,
                variables: &[#(#variables),*],
                pattern: #pattern,
            }
        }
    });
    let decimal_plurals = language.decimal_plurals;

    quote! {
        #krate::__private::ErrorTexts {
            messages: &[#(#messages),*],
            decimal_plurals: #decimal_plurals,
        }
    }
}

fn tracked(path: &str) -> TokenStream {
    let path = format!("/{path}");

    quote! {
        const _: &str =
            ::core::include_str!(::core::concat!(::core::env!("CARGO_MANIFEST_DIR"), #path));
    }
}
