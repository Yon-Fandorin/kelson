//! Reads the package's code style, parses the error definition, and collects the generated items.

use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::DeriveInput;

use super::{code_style::CodeStyle, model::Model};

pub fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    let style = CodeStyle::from_manifest(input.ident.span())?;

    // At the span of a derive, rustc does not warn when the type itself is deprecated.
    let mut input = input.clone();
    let span = Span::call_site().located_at(input.ident.span());
    input.ident.set_span(span);

    Model::parse_with_style(&input, style).map(|model| model.generate())
}

impl Model<'_> {
    pub fn generate(&self) -> TokenStream {
        let display = self.display_impl();
        let error = self.error_impl();
        let conversions = self.conversions();
        let coded_error = self.coded_error_impl();
        let inherent = self.inherent_impl();
        let registration = self.registration();

        quote! {
            // Track package style changes even when the manifest has no style yet.
            const _: &str = ::core::include_str!(::core::env!("CARGO_MANIFEST_PATH"));
            #display
            #error
            #conversions
            #coded_error
            #inherent
            #registration
        }
    }
}
