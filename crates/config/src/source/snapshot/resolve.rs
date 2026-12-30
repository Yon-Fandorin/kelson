use std::collections::HashMap;

use figment::{
    Figment,
    value::{Num, Tag, Value},
};

use crate::source::{
    key_order::in_key_order,
    reference::{self, References},
};

#[derive(PartialEq)]
pub struct Origin {
    pub name: String,
    pub file: bool,
}

// Replaces references in `value` and its children and records each value's origin and the text
// its field type reads. Leaves the failing path in place for the diagnostic.
pub fn resolve_value(
    value: &mut Value,
    path: &mut Vec<String>,
    references: &mut Option<References<'_>>,
    layers: &Figment,
    origins: &mut HashMap<Tag, Origin>,
    written: &HashMap<&str, (String, String)>,
    texts: &mut HashMap<Vec<String>, String>,
) -> Result<(), reference::Rejection> {
    let origin = layers.get_metadata(value.tag()).map(|meta| {
        origins.entry(value.tag()).or_insert_with(|| Origin {
            name: meta.name.to_string(),
            file: meta.source.is_some(),
        })
    });

    // The keys tell the value that a variable set from the tables around it.
    if let Some(origin) = origin
        && let Some((key, text)) = written.get(origin.name.as_str())
        && path.iter().eq(key.split('.'))
    {
        texts.insert(path.clone(), text.clone());
    }

    match value {
        Value::Num(_, number) => {
            *number = normalize_number(*number)?;
        },
        Value::String(_, text) => {
            let Some(references) = references else {
                return Ok(());
            };

            if !text.contains("${") {
                return Ok(());
            }

            let single = reference::is_single(text);
            *text = references.expand(text)?;
            // A field's type reads what replaces a whole reference, and no text that holds more.
            if single {
                texts.insert(path.clone(), text.clone());
            } else {
                texts.remove(path);
            }
        },
        Value::Dict(_, fields) => {
            for (name, field) in in_key_order(fields) {
                path.push(name.clone());
                resolve_value(field, path, references, layers, origins, written, texts)?;
                path.pop();
            }
        },
        Value::Array(_, items) => {
            for (index, item) in items.iter_mut().enumerate() {
                path.push(index.to_string());
                resolve_value(item, path, references, layers, origins, written, texts)?;
                path.pop();
            }
        },
        _ => {},
    }

    Ok(())
}

// Validator stores rejected integers as JSON numbers, which must fit in `i64` or `u64`.
// `i64` comes first because an enum reads an unsigned number as the index of a variant.
fn normalize_number(number: Num) -> Result<Num, &'static str> {
    let integer = if let Some(value) = number.to_i128() {
        i64::try_from(value)
            .map(Num::I64)
            .or_else(|_| u64::try_from(value).map(Num::U64))
    } else if let Some(value) = number.to_u128() {
        i64::try_from(value)
            .map(Num::I64)
            .or_else(|_| u64::try_from(value).map(Num::U64))
    } else {
        return Ok(number);
    };

    integer.map_err(|_| "integer out of range")
}
