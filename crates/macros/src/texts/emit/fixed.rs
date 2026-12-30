//! Generates `Fixed`, which has a constant for each text of words alone.

use proc_macro2::{Ident, Span, TokenStream};
use quote::quote;

use super::{language::Language, lints::allowed_lints};
use crate::texts::{input::Input, variants::Variant};

// Returns `Fixed` with a constant for each of `variants` that has no value and that every one of
// `languages` holds as its words stand.
pub fn fixed_type(input: &Input, variants: &[Variant], languages: &[Language]) -> TokenStream {
    let krate = &input.krate;
    let doc = format!(
        "A text of `{}` that is words alone, as a `Copy` value.",
        input.directory.value()
    );
    let constants = variants
        .iter()
        .enumerate()
        .filter(|(index, variant)| {
            variant.fields.is_empty()
                && languages
                    .iter()
                    .all(|language| language.texts.lendable(*index))
        })
        .map(|(index, variant)| {
            // The macro's span keeps rustc from reporting that the constant is unused or not in
            // upper case. A text that nothing uses is still reported, as its variant, and the path
            // to the variant makes a use of the constant a use of the text.
            let name = Ident::new(&variant.name, Span::call_site());
            let doc = &variant.doc;

            quote! {
                #[doc = #doc]
                pub const #name: Self = {
                    let _ = &Text::#name;

                    Self(#index)
                };
            }
        });
    let allowed = allowed_lints();

    quote! {
        #[doc = #doc]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #allowed
        pub struct Fixed(usize);

        #allowed
        impl Fixed {
            #(#constants)*

            /// Returns this text in `language`, borrowed from the program. It is the text that
            /// `Language::text` returns for the variant of the same name.
            #[must_use]
            pub fn get(self, language: #krate::Language) -> &'static str {
                #krate::__private::fixed(language, __translations(), self.0)
            }
        }
    }
}
