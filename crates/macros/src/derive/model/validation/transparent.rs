//! Checks whether a variant can delegate to its inner error.

use proc_macro2::Span;
use syn::Ident;

use super::super::Field;

// Checks that `#[error(transparent)]` appears alone on an enum variant with one field.
// The field must have no field options and its type cannot be `Option`.
pub fn check_transparent(
    has_other_options: bool,
    ident: Option<&Ident>,
    fields: &[Field],
    attr_span: Span,
    span: Span,
) -> syn::Result<()> {
    if has_other_options {
        return Err(syn::Error::new(
            attr_span,
            "`transparent` takes no other options",
        ));
    }

    if ident.is_none() {
        return Err(syn::Error::new(span, "`transparent` is for enum variants"));
    }

    if fields.len() != 1 {
        return Err(syn::Error::new(
            span,
            "`transparent` needs exactly one field",
        ));
    }

    if fields[0].option.is_some() {
        return Err(syn::Error::new(
            span,
            "a `transparent` field takes no field options",
        ));
    }

    if fields[0].optional_type().is_some() {
        return Err(syn::Error::new(
            span,
            "`transparent` takes its text and code from the inner error, and an `Option` has \
             neither when it is `None`. Give the variant a kind and a message, and mark the field \
             `#[source]` or `#[from]`",
        ));
    }

    Ok(())
}
