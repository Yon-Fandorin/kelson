use std::borrow::Cow;

use kelson_i18n::Value;

use crate::Args;

// Returns the arguments as a catalog takes them. A `null` one is left out, as a missing one.
pub fn values(args: &Args) -> Vec<(&str, Value<'_>)> {
    args.iter()
        .filter_map(|(name, value)| {
            let value = match value {
                serde_json::Value::Null => return None,
                serde_json::Value::String(text) => Value::Text(Cow::Borrowed(text)),
                serde_json::Value::Number(number) => match number.as_i64() {
                    Some(integer) => Value::Integer(integer),
                    // An integer beyond `i64` is written out, also one beyond `u64`, which
                    // `serde_json/arbitrary_precision` holds.
                    None if !number.is_f64() => Value::Text(number.to_string().into()),
                    None => number
                        .as_f64()
                        .filter(|number| number.is_finite())
                        .map_or_else(|| Value::Text(number.to_string().into()), Value::Float),
                },
                other => Value::Text(other.to_string().into()),
            };

            Some((name, value))
        })
        .collect()
}
