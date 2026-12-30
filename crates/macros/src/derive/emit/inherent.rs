//! Generates the code constants and wrapping helpers of the type's inherent implementation.

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use syn::{Visibility, ext::IdentExt, parse_quote};

use super::{
    super::{
        model::{Field, Model, Spec, Variant},
        names,
    },
    tokens::{stored_source, variant_tokens},
};

impl Model<'_> {
    pub fn inherent_impl(&self) -> TokenStream {
        let ident = &self.input.ident;
        let vis = &self.input.vis;
        let where_clause = &self.input.generics.where_clause;

        let constants: Vec<TokenStream> = self
            .variants
            .iter()
            .filter_map(|variant| {
                let Spec::Normal(normal) = &variant.spec else { return None };

                let name = &normal.constant;
                let code = &normal.code;
                let doc = format!("Error code `{code}`.");

                Some(quote! {
                    #[doc = #doc]
                    #vis const #name: ::kelson_error::Code<'static> = ::kelson_error::Code::new(#code);
                })
            })
            .collect();

        // Helpers stop at the crate boundary, so that the public API of a library gains no
        // function that its author did not write.
        let helper_vis = match vis {
            Visibility::Public(_) => parse_quote!(pub(crate)),
            narrower => narrower.clone(),
        };

        let helpers: Vec<TokenStream> = if self.helpers {
            self.variants
                .iter()
                .filter_map(|variant| helper(variant, &helper_vis))
                .collect()
        } else {
            Vec::new()
        };

        quote! {
            #[automatically_derived]
            #[allow(dead_code)]
            impl #ident #where_clause {
                #(#constants)*
                #(#helpers)*
            }
        }
    }
}

// Generates, for a variant with a source and other fields, an associated function on the enum.
// Its name is the variant's snake case spelling with the keyword adjustments from
// `names::function_name`. It takes the other fields and returns a closure that wraps the source in
// that variant. For an `Option` source, the closure takes the type inside it, which is what
// `map_err` passes.
fn helper(variant: &Variant, vis: &Visibility) -> Option<TokenStream> {
    let ident = variant.ident.as_ref()?;
    let source = variant.fields.iter().find(|field| field.source)?;
    let others: Vec<&Field> = variant
        .fields
        .iter()
        .filter(|field| !field.source)
        .collect();
    if others.is_empty() {
        return None;
    }

    let name = names::function_name(&names::snake_case(&ident.unraw().to_string()));
    let param = |field: &Field| match &field.member {
        syn::Member::Named(ident) => ident.clone(),
        syn::Member::Unnamed(_) => format_ident!("field{}", field.index),
    };

    // Parameters use the field names for readability in rustdoc. A constant in scope with the
    // same name turns the parameter into a constant pattern, which does not compile. Such an enum
    // disables the helpers with `#[error(helpers = false)]`.
    let params = others.iter().map(|field| {
        let param = param(field);
        let ty = &field.ty;

        quote! { #param: impl ::core::convert::Into<#ty> }
    });

    let converts = others.iter().map(|field| {
        let param = param(field);

        quote! { let #param = ::core::convert::Into::into(#param); }
    });

    let source_binding = format_ident!("__kelson_source", span = Span::mixed_site());
    let (source_ty, stored) = stored_source(source, &source_binding);
    let construct = variant_tokens(variant, |field| {
        if field.source {
            stored.clone()
        } else {
            let param = param(field);

            quote!(#param)
        }
    });

    let doc = format!("Wraps a source error as [`Self::{ident}`], for `.map_err(..)`.");

    Some(quote! {
        #[doc = #doc]
        #[allow(clippy::redundant_field_names)]
        #vis fn #name(#(#params),*) -> impl ::core::ops::FnOnce(#source_ty) -> Self {
            #(#converts)*
            move |#source_binding| #construct
        }
    })
}
