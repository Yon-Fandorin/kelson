//! Builds the format arguments shared by display and public messages.

use std::collections::BTreeSet;

use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::{Ident, LitStr};

use super::{
    super::{model::Field, template::Template},
    tokens::binding,
};

// Returns the `format!` string and named arguments for a template. Arguments are named by field
// position and formatting, so they never depend on the user's field names.
pub fn format_args(template: &Template, fields: &[Field]) -> (LitStr, Vec<TokenStream>) {
    let mut used: Vec<(String, &Field, bool)> = Vec::new();
    let format = template.format_string(|placeholder| {
        let Some(field) = fields
            .iter()
            .find(|field| field.matches(&placeholder.target))
        else {
            return String::new();
        };

        let display = placeholder.is_display();
        let name = if display {
            format!("__a{}_display", field.index)
        } else {
            format!("__a{}", field.index)
        };

        used.push((name.clone(), field, display));

        name
    });

    let mut seen = BTreeSet::new();
    let args = used
        .into_iter()
        .filter(|(name, _, _)| seen.insert(name.clone()))
        .map(|(name, field, display)| {
            let name = Ident::new(&name, Span::call_site());
            let binding = binding(field);

            if display {
                quote! { #name = {
                    use ::kelson_error::__private::DisplayPath as _;
                    ::kelson_error::__private::DisplayField(#binding).__kelson_display()
                } }
            } else {
                quote! { #name = #binding }
            }
        })
        .collect();

    (LitStr::new(&format, Span::call_site()), args)
}
