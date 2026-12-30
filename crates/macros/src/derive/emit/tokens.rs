//! Builds the impl headers, match arms, bindings and source conversions the generators share.

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, format_ident, quote};
use syn::{Ident, Type};

use super::super::model::{Field, Model, Style, Variant};

impl Model<'_> {
    pub fn header(&self, trait_path: &TokenStream) -> TokenStream {
        let ident = &self.input.ident;
        let where_clause = &self.input.generics.where_clause;

        quote! {
            #[automatically_derived]
            impl #trait_path for #ident #where_clause
        }
    }

    // Generates a `match self` with one arm per enum variant, or one destructuring arm for a
    // struct.
    pub fn arms(&self, mut body: impl FnMut(&Variant) -> TokenStream) -> TokenStream {
        let arms = self.variants.iter().map(|variant| {
            let pattern = variant_tokens(variant, |field| binding(field).into_token_stream());
            let body = body(variant);

            quote! { #pattern => { #body } }
        });

        quote! {
            #[allow(unused_variables)]
            match self { #(#arms)* }
        }
    }
}

// Returns the tokens of a variant's pattern or constructor, taking each field's tokens from
// `value`. Patterns and constructors use the same field layout.
pub fn variant_tokens(
    variant: &Variant,
    mut value: impl FnMut(&Field) -> TokenStream,
) -> TokenStream {
    let path = path_of(variant);

    match variant.style {
        Style::Named => {
            let fields = variant.fields.iter().map(|field| {
                let member = &field.member;
                let value = value(field);

                quote! { #member: #value }
            });

            quote! { #path { #(#fields),* } }
        },
        Style::Tuple => {
            let values = variant.fields.iter().map(&mut value);

            quote! { #path ( #(#values),* ) }
        },
        Style::Unit => quote! { #path },
    }
}

fn path_of(variant: &Variant) -> TokenStream {
    match &variant.ident {
        Some(ident) => quote!(Self::#ident),
        None => quote!(Self),
    }
}

// Returns the type that a conversion takes for a source field and the expression that stores
// `value` in the field. For an `Option` field, they are the type inside it and `Some(value)`.
pub fn stored_source<'a>(field: &'a Field, value: &Ident) -> (&'a Type, TokenStream) {
    match field.optional_type() {
        Some(inner) => (inner, quote!(::core::option::Option::Some(#value))),
        None => (&field.ty, quote!(#value)),
    }
}

// Returns the binding for a field in generated patterns. Stable Rust has no hygiene for bindings
// against constants in scope, so generated names use the reserved `__kelson_` prefix.
pub fn binding(field: &Field) -> Ident {
    format_ident!("__kelson_f{}", field.index, span = Span::mixed_site())
}
