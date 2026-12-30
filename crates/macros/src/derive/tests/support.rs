use proc_macro2::TokenStream;
use quote::ToTokens;
use syn::DeriveInput;

use super::super::{code_style::CodeStyle, model::Model};

pub fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    Model::parse_with_style(input, CodeStyle::default()).map(|model| model.generate())
}

// Returns the error message the derive reports for `input`.
pub fn error(input: DeriveInput) -> String {
    match expand(&input) {
        Ok(_) => panic!("expected a compile error for {}", input.to_token_stream()),
        Err(error) => error.to_string(),
    }
}
