//! Generates the `Display`, `std::error::Error`, and `From` implementations.

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::spanned::Spanned;

use super::{
    super::model::{Model, Spec},
    format_args::format_args,
    tokens::{binding, stored_source, variant_tokens},
};

impl Model<'_> {
    pub fn display_impl(&self) -> TokenStream {
        let header = self.header(&quote!(::core::fmt::Display));
        let arms = self.arms(|variant| match &variant.spec {
            Spec::Transparent => {
                let binding = binding(&variant.fields[0]);

                quote! { ::core::fmt::Display::fmt(#binding, __kelson_formatter) }
            },
            Spec::Normal(normal) => {
                let (format, args) = format_args(&normal.display_template, &variant.fields);

                quote! { ::core::write!(__kelson_formatter, #format #(, #args)*) }
            },
        });

        quote! {
            #header {
                fn fmt(&self, __kelson_formatter: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                    #arms
                }
            }
        }
    }

    pub fn error_impl(&self) -> TokenStream {
        let header = self.header(&quote!(::std::error::Error));
        let arms = self.arms(|variant| match &variant.spec {
            Spec::Transparent => {
                let binding = binding(&variant.fields[0]);

                quote! {
                    ::std::error::Error::source(#binding.__kelson_as_dyn_error())
                }
            },
            Spec::Normal(_) => match variant.fields.iter().find(|field| field.source) {
                Some(field) => {
                    let binding = binding(field);
                    // With `?`, `source` returns `None` when an optional cause is absent.
                    let cause = if field.optional_type().is_some() {
                        quote!(::core::option::Option::as_ref(#binding)?)
                    } else {
                        binding.into_token_stream()
                    };

                    quote_spanned! {field.ty.span()=>
                        ::core::option::Option::Some(#cause.__kelson_as_dyn_error())
                    }
                },
                None => quote! { ::core::option::Option::None },
            },
        });

        quote! {
            #header {
                fn source(&self) -> ::core::option::Option<&(dyn ::std::error::Error + 'static)> {
                    #[allow(unused_imports)]
                    use ::kelson_error::__private::AsDynError as _;
                    #arms
                }
            }
        }
    }

    pub fn conversions(&self) -> TokenStream {
        let ident = &self.input.ident;
        let where_clause = &self.input.generics.where_clause;
        let impls = self.variants.iter().filter_map(|variant| {
            let field = variant.fields.iter().find(|field| field.from)?;
            let source = format_ident!("__kelson_source", span = Span::mixed_site());
            let (ty, stored) = stored_source(field, &source);
            let construct = variant_tokens(variant, |_| stored.clone());

            Some(quote! {
                #[automatically_derived]
                #[allow(deprecated)]
                impl ::core::convert::From<#ty> for #ident #where_clause {
                    fn from(#source: #ty) -> Self {
                        #construct
                    }
                }
            })
        });

        quote! { #(#impls)* }
    }
}
