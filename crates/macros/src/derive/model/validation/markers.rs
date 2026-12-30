//! Checks field markers on structs and nontransparent variants.

use proc_macro2::Span;

use super::super::{Field, FieldOption};

pub fn check_markers(fields: &[Field], span: Span) -> syn::Result<()> {
    if fields.iter().filter(|field| field.source).count() > 1 {
        return Err(syn::Error::new(span, "only one field can be the source"));
    }

    if fields.iter().any(|field| field.from) && fields.len() != 1 {
        return Err(syn::Error::new(
            span,
            "`#[from]` requires a single field. For additional fields, use `#[source]` and \
             construct the error in a `map_err` closure.",
        ));
    }

    for option in [FieldOption::Violations, FieldOption::RetryAfter] {
        let count = fields
            .iter()
            .filter(|field| field.option == Some(option))
            .count();
        if count > 1 {
            return Err(syn::Error::new(
                span,
                "mark at most one field each as `violations` or `retry_after`",
            ));
        }
    }

    Ok(())
}
