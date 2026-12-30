//! Parses the `#[error(..)]` options of structs and variants.

use proc_macro2::Span;
use syn::{Attribute, Ident, LitInt, LitStr};

use super::{
    kinds::{kind_of, unknown_kind},
    syntax::{Item, Value, error_items, expect_str, first_time, reject_field_markers},
};

// Options collected from `#[error(..)]` on a variant or struct before validation.
#[derive(Default)]
pub struct Options {
    pub transparent: bool,
    pub kind: Option<Ident>,
    pub code: Option<LitStr>,
    pub display: Option<LitStr>,
    pub message: Option<LitStr>,
    pub help: Option<LitStr>,
    // `true` selects `backoff`, `false` selects `never`, and `None` uses the kind's default.
    pub retry: Option<bool>,
    pub status: Option<LitInt>,
    // Option names, recorded to detect duplicates, enforce kind-first ordering, and check that
    // `transparent` appears alone.
    seen: Vec<String>,
}

impl Options {
    pub fn has_other_options(&self) -> bool {
        self.seen.len() > 1
    }
}

pub fn parse_options(
    attrs: &[Attribute],
    span: Span,
    what: &str,
    example: &str,
) -> syn::Result<(Span, Options)> {
    reject_field_markers(attrs)?;
    let mut attr_lists = error_items(attrs)?;
    let Some((attr_span, items)) = attr_lists.pop() else {
        return Err(syn::Error::new(
            span,
            format!("this {what} needs an error definition, for example {example}"),
        ));
    };

    if !attr_lists.is_empty() {
        return Err(syn::Error::new(
            attr_span,
            format!("use one `#[error(..)]` per {what}"),
        ));
    }

    Ok((attr_span, parse_items(items)?))
}

fn parse_items(items: Vec<Item>) -> syn::Result<Options> {
    // Mirrors the status range accepted by `kelson_error::status::valid_status`.
    const MIN_STATUS: u16 = 400;
    const MAX_STATUS: u16 = 599;

    let mut options = Options::default();
    for item in items {
        match item {
            Item::Word(word) if word == "transparent" => {
                first_time(&mut options.seen, "transparent", word.span())?;
                options.transparent = true;
            },
            Item::Word(word) => match kind_of(&word) {
                Some(found) => {
                    first_time(&mut options.seen, "kind", word.span())?;
                    if options.seen.len() > 1 {
                        return Err(syn::Error::new(
                            word.span(),
                            format!("put the kind first, as in `#[error({word}, \"...\")]`"),
                        ));
                    }

                    options.kind = Some(found);
                },
                None => return Err(unknown_kind(&word)),
            },
            Item::Text(lit) => {
                first_time(&mut options.seen, "message text", lit.span())?;
                options.display = Some(lit);
            },
            Item::Pair(name, value) => {
                let key = name.to_string();
                first_time(&mut options.seen, &key, name.span())?;
                match key.as_str() {
                    "code" => options.code = Some(expect_str(&name, value)?),
                    "message" => options.message = Some(expect_str(&name, value)?),
                    "help" => options.help = Some(expect_str(&name, value)?),
                    "retry" => match value {
                        Value::Word(word) if word == "never" => options.retry = Some(false),
                        Value::Word(word) if word == "backoff" => options.retry = Some(true),
                        _ => {
                            return Err(syn::Error::new(
                                name.span(),
                                "`retry` takes `never` or `backoff`",
                            ));
                        },
                    },
                    "status" => match value {
                        Value::Int(lit) => {
                            let status: u16 = lit.base10_parse()?;
                            if !(MIN_STATUS..=MAX_STATUS).contains(&status) {
                                return Err(syn::Error::new(
                                    lit.span(),
                                    format!(
                                        "an error status is between {MIN_STATUS} and {MAX_STATUS}"
                                    ),
                                ));
                            }

                            options.status = Some(lit);
                        },
                        _ => return Err(syn::Error::new(name.span(), "`status` takes a number")),
                    },
                    other => {
                        return Err(syn::Error::new(
                            name.span(),
                            format!(
                                "unknown option `{other}`; expected `code`, `message`, `help`, \
                                 `retry`, or `status`"
                            ),
                        ));
                    },
                }
            },
        }
    }

    Ok(options)
}
