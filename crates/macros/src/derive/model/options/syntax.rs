//! Parses the items inside `#[error(..)]` and checks their values and repetition.
//! Rejects `#[source]` and `#[from]` outside a field.

use proc_macro2::Span;
use syn::{
    Attribute, Ident, LitBool, LitInt, LitStr, Token,
    ext::IdentExt,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
    spanned::Spanned,
};

// One item inside `#[error(..)]`.
pub enum Item {
    // A bare identifier for a kind, `transparent`, or a field flag such as `skip`.
    Word(Ident),
    // A string literal for the message template.
    Text(LitStr),
    // A name and a value paired as `name = value`.
    Pair(Ident, Value),
}

pub enum Value {
    Str(LitStr),
    Int(LitInt),
    Bool(LitBool),
    Word(Ident),
}

impl Parse for Item {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        if input.peek(LitStr) {
            return Ok(Self::Text(input.parse()?));
        }

        let name: Ident = input.call(Ident::parse_any)?;
        if !input.peek(Token![=]) {
            return Ok(Self::Word(name));
        }

        input.parse::<Token![=]>()?;
        let value = if input.peek(LitStr) {
            Value::Str(input.parse()?)
        } else if input.peek(LitInt) {
            Value::Int(input.parse()?)
        } else if input.peek(LitBool) {
            Value::Bool(input.parse()?)
        } else {
            Value::Word(input.call(Ident::parse_any)?)
        };

        Ok(Self::Pair(name, value))
    }
}

fn named_attrs(attrs: &[Attribute]) -> impl Iterator<Item = (&Attribute, Ident)> {
    attrs.iter().filter_map(|attr| {
        let name = attr.path().get_ident()?.unraw();

        Some((attr, name))
    })
}

pub fn source_markers(attrs: &[Attribute]) -> impl Iterator<Item = (&Attribute, Ident)> {
    named_attrs(attrs).filter(|(_, name)| name == "source" || name == "from")
}

pub fn reject_field_markers(attrs: &[Attribute]) -> syn::Result<()> {
    if let Some((attr, name)) = source_markers(attrs).next() {
        return Err(syn::Error::new(
            attr.span(),
            format!("put `#[{name}]` on the field that holds the source error"),
        ));
    }

    Ok(())
}

pub fn error_items(attrs: &[Attribute]) -> syn::Result<Vec<(Span, Vec<Item>)>> {
    let mut found = Vec::new();
    for (attr, name) in named_attrs(attrs) {
        if name != "error" {
            continue;
        }

        let items = attr.parse_args_with(Punctuated::<Item, Token![,]>::parse_terminated)?;
        found.push((attr.span(), items.into_iter().collect()));
    }

    Ok(found)
}

pub fn expect_str(name: &Ident, value: Value) -> syn::Result<LitStr> {
    match value {
        Value::Str(lit) => Ok(lit),
        _ => Err(syn::Error::new(
            name.span(),
            format!("`{name}` takes a string"),
        )),
    }
}

pub fn expect_bool(name: &Ident, value: Value) -> syn::Result<bool> {
    match value {
        Value::Bool(lit) => Ok(lit.value),
        _ => Err(syn::Error::new(
            name.span(),
            format!("`{name}` takes `true` or `false`"),
        )),
    }
}

// Records that the option `name` was given, failing if it already was.
pub fn first_time(seen: &mut Vec<String>, name: &str, span: Span) -> syn::Result<()> {
    if seen.iter().any(|existing| existing == name) {
        return Err(syn::Error::new(
            span,
            format!("`{name}` is given more than once"),
        ));
    }

    seen.push(name.to_owned());

    Ok(())
}
