//! Generates the `Text` enum and how the values of its variants are read.

use std::collections::BTreeMap;

use proc_macro2::{Ident, Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};

use super::lints::allowed_lints;
use crate::texts::{
    input::Input,
    variants::{Field, Variant},
};

// Returns the `Text` enum with a variant for each of `variants`.
pub fn text_enum(input: &Input, variants: &[Variant]) -> TokenStream {
    // rustc needs a span from the app's source to warn about unused variants in a private module.
    // The field braces need that span too, or one variant can suppress warnings for the others.
    // We exempt variants referenced by another message or term.
    let span = input
        .languages
        .first()
        .map_or_else(Span::call_site, |listed| listed.tag.span());
    let doc = format!("The texts of `{}`.", input.directory.value());
    let allowed = allowed_lints();
    let variants = variants.iter().map(|variant| {
        let name = Ident::new(&variant.name, span);
        let doc = &variant.doc;
        let used = variant.referenced.then(|| quote!(#[allow(dead_code)]));
        let fields = variant.fields.iter().map(|field| {
            let name = field_ident(field);
            let doc = format!("`${}` in the translations.", field.variable);
            let kind = if field.number {
                quote!(i64)
            } else {
                let krate = &input.krate;

                quote!(#krate::__private::String)
            };

            quote!(#[doc = #doc] #name: #kind)
        });
        let fields = (!variant.fields.is_empty()).then(|| quote_spanned!(span=> { #(#fields),* }));

        quote!(#[doc = #doc] #used #name #fields)
    });

    quote! {
        #[doc = #doc]
        #[derive(Clone, Debug, PartialEq, Eq)]
        #allowed
        pub enum Text {
            #(#variants),*
        }
    }
}

// Returns the `Localize` impl of `Text`, by which `kelson_i18n` reads its values.
pub fn localize_impl(input: &Input, variants: &[Variant]) -> TokenStream {
    let krate = &input.krate;
    let indexes = variants.iter().enumerate().map(|(index, variant)| {
        let name = format_ident!("{}", variant.name);

        quote!(Self::#name { .. } => #index)
    });
    let index = if variants.is_empty() {
        quote!(match *self {})
    } else {
        quote!(match self { #(#indexes),* })
    };

    let places = places(krate, variants);
    let allowed = allowed_lints();

    quote! {
        #allowed
        impl #krate::Localize for Text {
            fn __translations(&self) -> &'static #krate::__private::Translations {
                __translations()
            }

            fn __index(&self) -> usize {
                #index
            }

            fn __field(
                &self,
                place: usize,
            ) -> ::core::option::Option<(&'static str, #krate::__private::Field<'_>)> {
                match place {
                    #(#places,)*
                    _ => ::core::option::Option::None,
                }
            }
        }
    }
}

// Returns one arm for each place a value can be at. The variants whose value there has one name
// and kind share an inner arm, which keeps the program small.
fn places(krate: &syn::Path, variants: &[Variant]) -> Vec<TokenStream> {
    let mut places: BTreeMap<usize, BTreeMap<(&str, bool), Vec<TokenStream>>> = BTreeMap::new();
    for variant in variants {
        let name = format_ident!("{}", variant.name);
        for (place, field) in variant.fields.iter().enumerate() {
            let ident = field_ident(field);
            places
                .entry(place)
                .or_default()
                .entry((&field.name, field.number))
                .or_default()
                .push(quote!(Self::#name { #ident: value, .. }));
        }
    }

    let variant_count = variants.len();

    places
        .into_iter()
        .map(|(place, kinds)| {
            // The last arm is for the variants without a value here. With none, it would be
            // unreachable, and an `allow` of that lint fails in an app that forbids the lint.
            let with_value: usize = kinds.values().map(Vec::len).sum();
            let rest =
                (with_value < variant_count).then(|| quote!(_ => ::core::option::Option::None,));
            let arms = kinds.into_iter().map(|((name, number), variants)| {
                let value = if number {
                    quote!(Integer(*value))
                } else {
                    quote!(Text(value))
                };

                quote! {
                    #(#variants)|* => {
                        ::core::option::Option::Some((#name, #krate::__private::Field::#value))
                    }
                }
            });

            quote! {
                #place => match self {
                    #(#arms)*
                    #rest
                }
            }
        })
        .collect()
}

fn field_ident(field: &Field) -> Ident {
    if field.raw {
        Ident::new_raw(&field.name, Span::call_site())
    } else {
        Ident::new(&field.name, Span::call_site())
    }
}
