//! Reads the fields of a variant or struct and the options on them.

use syn::{Fields, Member, ext::IdentExt, spanned::Spanned};

use super::{
    super::{Field, FieldOption},
    syntax::{Item, error_items, first_time, source_markers},
};

pub fn parse_fields(fields: &Fields, transparent: bool) -> syn::Result<Vec<Field>> {
    let mut parsed = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let member = match &field.ident {
            Some(ident) => Member::Named(ident.clone()),
            None => Member::Unnamed(index.into()),
        };

        let mut parsed_field = Field {
            member,
            index,
            ty: field.ty.clone(),
            source: field
                .ident
                .as_ref()
                .is_some_and(|ident| ident.unraw() == "source"),
            from: false,
            option: None,
        };

        let mut seen = Vec::new();
        for (attr, name) in source_markers(&field.attrs) {
            if !matches!(attr.meta, syn::Meta::Path(_)) {
                return Err(syn::Error::new(
                    attr.span(),
                    format!("`#[{name}]` takes no arguments"),
                ));
            }

            if transparent && name == "source" {
                return Err(syn::Error::new(
                    attr.span(),
                    "remove `#[source]` because `transparent` forwards the inner error's source",
                ));
            }

            first_time(&mut seen, &name.to_string(), attr.span())?;
            parsed_field.source = true;
            parsed_field.from |= name == "from";
        }

        for (_, items) in error_items(&field.attrs)? {
            for item in items {
                match item {
                    Item::Word(word) => {
                        let option = match word.to_string().as_str() {
                            "skip" => FieldOption::Skip,
                            "violations" => FieldOption::Violations,
                            "retry_after" => FieldOption::RetryAfter,
                            _ => {
                                return Err(syn::Error::new(
                                    word.span(),
                                    "unknown field option; expected `skip`, `violations`, or `retry_after`",
                                ));
                            },
                        };

                        if parsed_field.option.is_some() {
                            return Err(syn::Error::new(
                                word.span(),
                                "choose only one of `skip`, `violations`, or `retry_after` per field",
                            ));
                        }

                        parsed_field.option = Some(option);
                    },
                    Item::Text(lit) => {
                        return Err(syn::Error::new(lit.span(), "fields take no message"));
                    },
                    Item::Pair(name, _) => {
                        return Err(syn::Error::new(name.span(), "unknown field option"));
                    },
                }
            }
        }

        parsed.push(parsed_field);
    }

    Ok(parsed)
}
