//! Maps the first validation failure to a key in the merged settings.

use figment::value::Value;
use validator::{ValidationErrors, ValidationErrorsKind};

use crate::diagnostic::single_line_message;

pub struct Failure {
    pub keys: Vec<String>,
    // Number of leading `keys` that name the outermost array on the way to the failure.
    pub collection_depth: Option<usize>,
    pub reason: &'static str,
    pub message: Option<String>,
}

// `keys` is the path of `value`, and the keys of the failure continue it.
pub fn failure(mut errors: &ValidationErrors, value: &Value, mut keys: Vec<String>) -> Failure {
    let mut collection_depth = None;
    let mut value = Some(value);
    let mut reason = "validation failed";
    let mut message = None;

    // A validation map has no stable iteration order. Report one consistent failure.
    while let Some((field, kind)) = errors.errors().iter().min_by_key(|(field, _)| *field) {
        // A list validated directly has a synthetic field. A table can have a real
        // field with the same spelling.
        let list_root = field == "_tmp_validator"
            && matches!(kind, ValidationErrorsKind::List(_))
            && matches!(value, Some(Value::Array(..)));
        // The validator files the errors of a struct-level rule under `__all__`.
        if field != "__all__" && !list_root {
            let key = field.strip_prefix("r#").unwrap_or(field);
            keys.push(key.to_owned());
            value = value
                .and_then(Value::as_dict)
                .and_then(|fields| fields.get(key));
        }

        match kind {
            ValidationErrorsKind::Struct(nested) => errors = nested,
            ValidationErrorsKind::List(items) => {
                // Map validation supplies an ordinal without a key. Stop at the map.
                let Some(Value::Array(_, array)) = value else {
                    break;
                };

                let Some((index, nested)) = items.first_key_value() else {
                    break;
                };

                collection_depth.get_or_insert(keys.len());
                keys.push(index.to_string());
                value = array.get(*index);
                errors = nested;
            },
            ValidationErrorsKind::Field(rules) => {
                let Some(rule) = rules.first() else {
                    break;
                };

                reason = match rule.code.as_ref() {
                    "range" => "outside the allowed range",
                    "length" => "invalid length",
                    "email" => "invalid email address",
                    "url" => "invalid URL",
                    "required" => "missing required value",
                    _ => reason,
                };

                message = rule.message.as_deref().and_then(single_line_message);

                break;
            },
        }
    }

    Failure {
        keys,
        collection_depth,
        reason,
        message,
    }
}
