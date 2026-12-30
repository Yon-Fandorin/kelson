//! Parses and validates the options on events, commands, and requests.

use std::collections::HashSet;

use syn::{
    Attribute, Data, DeriveInput, Error, Field, GenericParam, Ident, LitBool, LitInt, LitStr,
    Result, Type, ext::IdentExt,
};

use super::{kind::Kind, route::check_route};

pub struct Options {
    // The topic of an event or command, or the method of a request.
    pub topic: LitStr,
    pub version: Option<u32>,
    pub key: Option<Ident>,
    pub durable: Option<bool>,
    pub response: Option<Type>,
    pub stream: Option<Type>,
    pub concurrency: Option<usize>,
    pub retry_max: Option<u32>,
}

pub fn parse_options(input: &DeriveInput, kind: Kind) -> Result<Options> {
    check_placement(input, kind)?;

    let name = &input.ident;
    let request = kind == Kind::Request;
    let route = kind.route();
    let mut topic = None;
    let mut version = None;
    let mut key = None;
    let mut durable = None;
    let mut response = None;
    let mut stream = None;
    let mut concurrency = None;
    let mut retry_max = None;
    let mut seen = HashSet::new();

    for attr in input
        .attrs
        .iter()
        .filter(|attr| is_message_attr(attr, kind))
    {
        attr.parse_nested_meta(|meta| {
            let option = meta.path.require_ident()?.to_string();
            if !seen.insert(option.clone()) {
                return Err(meta.error("duplicate message option"));
            }

            match option.as_str() {
                field if field == route => {
                    let value: LitStr = meta.value()?.parse()?;
                    check_route(&value, kind)?;
                    topic = Some(value);
                },
                "version" => {
                    let value = meta.value()?.parse::<LitInt>()?.base10_parse::<u32>()?;
                    if value == 0 {
                        return Err(meta.error("version must be positive"));
                    }

                    version = Some(value);
                },
                "key" if !request => key = Some(meta.value()?.parse::<Ident>()?),
                "durable" if !request => {
                    durable = Some(meta.value()?.parse::<LitBool>()?.value);
                },
                "response" if request => response = Some(meta.value()?.parse::<Type>()?),
                "stream" if request => stream = Some(meta.value()?.parse::<Type>()?),
                "concurrency" => {
                    let value = meta.value()?.parse::<LitInt>()?.base10_parse::<usize>()?;
                    if value == 0 {
                        return Err(meta.error("concurrency must be positive"));
                    }

                    concurrency = Some(value);
                },
                "retry" if !request => {
                    let mut max = None;
                    meta.parse_nested_meta(|nested| {
                        if !nested.path.is_ident("max") || max.is_some() {
                            return Err(nested.error("expected retry(max = N)"));
                        }

                        max = Some(nested.value()?.parse::<LitInt>()?.base10_parse::<u32>()?);

                        Ok(())
                    })?;

                    retry_max = Some(max.ok_or_else(|| meta.error("expected retry(max = N)"))?);
                },
                _ => return Err(meta.error("unsupported message option")),
            }

            Ok(())
        })?;
    }

    let topic = topic.ok_or_else(|| Error::new(name.span(), format!("missing {route}")))?;
    if request && response.is_none() {
        return Err(Error::new(name.span(), "missing response type"));
    }

    Ok(Options {
        topic,
        version,
        key,
        durable,
        response,
        stream,
        concurrency,
        retry_max,
    })
}

// Rust accepts derive helper attributes on fields and variants. Ignoring a
// misplaced key would silently disable ordering for the whole message.
fn check_placement(input: &DeriveInput, kind: Kind) -> Result<()> {
    let reject = |attrs: &[Attribute]| {
        if let Some(attr) = attrs.iter().find(|attr| is_message_attr(attr, kind)) {
            return Err(Error::new_spanned(
                attr,
                format!("put #[{}(...)] on the message type", kind.attribute()),
            ));
        }

        Ok(())
    };

    for param in &input.generics.params {
        reject(match param {
            GenericParam::Lifetime(param) => &param.attrs,
            GenericParam::Type(param) => &param.attrs,
            GenericParam::Const(param) => &param.attrs,
        })?;
    }

    let check_field = |field: &Field| reject(&field.attrs);

    match &input.data {
        Data::Struct(data) => data.fields.iter().try_for_each(check_field),
        Data::Enum(data) => data.variants.iter().try_for_each(|variant| {
            reject(&variant.attrs)?;

            variant.fields.iter().try_for_each(check_field)
        }),
        Data::Union(data) => data.fields.named.iter().try_for_each(check_field),
    }
}

fn is_message_attr(attr: &Attribute, kind: Kind) -> bool {
    attr.path()
        .get_ident()
        .is_some_and(|name| name.unraw() == kind.attribute())
}

#[cfg(test)]
mod tests;
