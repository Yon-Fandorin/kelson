//! Expansion of `#[register_error]`.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{ItemImpl, ext::IdentExt, spanned::Spanned};

pub fn expand(args: TokenStream, item: &ItemImpl) -> syn::Result<TokenStream> {
    if !args.is_empty() {
        return Err(syn::Error::new(
            args.span(),
            "`#[register_error]` takes no arguments",
        ));
    }

    let is_coded_error = item
        .trait_
        .as_ref()
        .and_then(|(path, _)| path.segments.last())
        .is_some_and(|segment| segment.ident.unraw() == "CodedError");
    if !is_coded_error {
        return Err(syn::Error::new(
            item.span(),
            "put `#[register_error]` on `impl CodedError for ..`",
        ));
    }

    if let Some(param) = item.generics.params.first() {
        return Err(syn::Error::new(
            param.span(),
            "`#[register_error]` cannot register a generic impl: `?` cannot recognize its \
             instances. Leave the attribute off and convert with `kelson_error::Error::from_coded(e)`",
        ));
    }

    let ty = &item.self_ty;

    Ok(quote! {
        #item
        #[allow(deprecated)]
        const _: () = {
            ::kelson_error::__private::inventory::submit! {
                ::kelson_error::__private::Registration::of::<#ty>()
            }
        };
    })
}

#[cfg(test)]
mod tests;
