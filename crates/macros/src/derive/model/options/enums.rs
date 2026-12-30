//! Parses the default error kind, code prefix and helper settings on an enum.

use syn::{Attribute, Ident, LitStr};

use super::{
    kinds::{kind_of, unknown_kind},
    syntax::{Item, error_items, expect_bool, expect_str, first_time, reject_field_markers},
};

// These options apply to the whole enum.
pub struct TypeOptions {
    pub kind: Option<Ident>,
    pub prefix: Option<LitStr>,
    pub helpers: bool,
}

pub fn parse_type_options(attrs: &[Attribute]) -> syn::Result<TypeOptions> {
    reject_field_markers(attrs)?;
    let mut options = TypeOptions {
        kind: None,
        prefix: None,
        helpers: true,
    };

    let mut seen = Vec::new();

    for (_, items) in error_items(attrs)? {
        for item in items {
            match item {
                Item::Word(word) => match kind_of(&word) {
                    Some(kind) => {
                        first_time(&mut seen, "kind", word.span())?;
                        options.kind = Some(kind);
                    },
                    None => return Err(unknown_kind(&word)),
                },
                Item::Text(lit) => {
                    return Err(syn::Error::new(
                        lit.span(),
                        "put messages on the variants; the enum takes only a default kind and \
                         options",
                    ));
                },
                Item::Pair(name, value) if name == "prefix" => {
                    first_time(&mut seen, "prefix", name.span())?;
                    options.prefix = Some(expect_str(&name, value)?);
                },
                Item::Pair(name, value) if name == "helpers" => {
                    first_time(&mut seen, "helpers", name.span())?;
                    options.helpers = expect_bool(&name, value)?;
                },
                Item::Pair(name, _) => {
                    return Err(syn::Error::new(
                        name.span(),
                        format!(
                            "unknown option `{name}`; an enum takes a kind, `prefix`, `helpers`"
                        ),
                    ));
                },
            }
        }
    }

    Ok(options)
}
