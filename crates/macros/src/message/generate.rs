//! Implements `Message` and the marker trait for each message kind.

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as Tokens};
use quote::quote;
use syn::{DeriveInput, Error, Result, parse_macro_input};

use super::{
    kind::Kind,
    options::{Options, parse_options},
};

pub fn expand(input: TokenStream, kind: Kind) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);

    generate(&input, kind)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

fn generate(input: &DeriveInput, kind: Kind) -> Result<Tokens> {
    let Options {
        topic,
        version,
        key,
        durable,
        response,
        stream,
        concurrency,
        retry_max,
    } = parse_options(input, kind)?;

    // At the span of a derive, rustc does not warn when the type itself is deprecated.
    let mut name = input.ident.clone();
    name.set_span(Span::call_site().located_at(name.span()));
    let version = version.map(|value| quote!(const VERSION: u32 = #value;));
    let durable = durable.map(|value| quote!(const DURABLE: bool = #value;));
    let concurrency = concurrency.map(|value| quote!(const CONCURRENCY: usize = #value;));
    let retry_max = retry_max.map(|value| quote!(const RETRY_MAX: u32 = #value;));
    let key_method = key.map(|field| {
        quote! {
            fn key(&self) -> ::core::option::Option<::std::string::String> {
                ::core::option::Option::Some(::std::string::ToString::to_string(&self.#field))
            }
        }
    });

    let reply = response.map_or_else(|| quote!(()), |ty| quote!(#ty));
    let stream = stream.map_or_else(|| quote!(()), |ty| quote!(#ty));
    let (marker, marker_items) = match kind {
        Kind::Event => (quote!(Event), None),
        Kind::Command => (quote!(Command), None),
        Kind::Request => (quote!(Request), Some(quote!(type Stream = #stream;))),
    };

    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();

    Ok(quote! {
        impl #impl_generics ::kelson_message::Message for #name #type_generics #where_clause {
            type Reply = #reply;
            const KIND: ::kelson_message::MessageKind = ::kelson_message::MessageKind::#marker;
            const TOPIC: &'static str = #topic;
            #version
            #durable
            #concurrency
            #retry_max
            #key_method
        }

        impl #impl_generics ::kelson_message::#marker for #name #type_generics #where_clause {
            #marker_items
        }
    })
}

#[cfg(test)]
mod tests;
