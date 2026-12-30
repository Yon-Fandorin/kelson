//! Generates the inventory entry for a derived error type.

use proc_macro2::TokenStream;
use quote::quote;

use super::super::model::Model;

impl Model<'_> {
    // Registers the type so that `?` finds it.
    pub fn registration(&self) -> TokenStream {
        let ident = &self.input.ident;

        quote! {
            ::kelson_error::__private::inventory::submit! {
                ::kelson_error::__private::Registration::of::<#ident>()
            }
        }
    }
}
