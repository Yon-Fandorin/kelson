//! Arguments: the values an error exposes to translations and clients.

use std::borrow::Cow;

use serde::{Serialize, Serializer, ser::SerializeMap};
use serde_json::Value;

// The deepest nesting of arrays and objects that a stored value keeps. Responses add levels of
// their own, and `kelson-jsonrpc` encodes at most 127.
const MAX_DEPTH: usize = 64;

/// Named values attached to an error, such as `order_id = "o-1234"`.
///
/// Translations use them as Fluent variables, and responses carry them in `args`. Each value is
/// stored as the JSON it serializes to, so a peer can read it back into the same type. `None` and
/// non-finite floats serialize to `null`, which is kept.
///
/// A value nested more than 64 arrays and objects deep is stored as its JSON text instead. This
/// leaves room for the levels a response adds, within the 127 that `kelson-jsonrpc` encodes.
///
/// Translations show booleans as `true` or `false` and arrays and objects as compact JSON. To
/// them, a `null` argument is a missing variable.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[cfg_attr(
    feature = "utoipa",
    schema(
        as = KelsonErrorArgs,
        value_type = Object,
        description = "Named arguments with arbitrary JSON values."
    )
)]
pub struct Args(Vec<(Cow<'static, str>, Value)>);

impl Args {
    /// Creates an empty argument list.
    #[must_use]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Adds the named argument, or replaces it. If the new value fails to serialize, the name is
    /// omitted, including any previous value.
    pub fn insert<V: Serialize + ?Sized>(&mut self, name: impl Into<Cow<'static, str>>, value: &V) {
        let name = name.into();
        self.0.retain(|(existing, _)| *existing != name);
        if let Ok(mut value) = serde_json::to_value(value) {
            if nests_deeper_than(&value, MAX_DEPTH) {
                value = Value::String(value.to_string());
            }

            self.0.push((name, value));
        }
    }

    /// Returns the argument named `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }

    /// Returns the arguments in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.0.iter().map(|(key, value)| (key.as_ref(), value))
    }

    /// Returns whether there are no arguments.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns the number of arguments.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl Serialize for Args {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, value) in &self.0 {
            map.serialize_entry(key.as_ref(), value)?;
        }

        map.end()
    }
}

// Returns whether `value` nests more than `depth` arrays and objects.
fn nests_deeper_than(value: &Value, depth: usize) -> bool {
    let deeper = |child| nests_deeper_than(child, depth - 1);

    match value {
        Value::Array(items) => depth == 0 || items.iter().any(deeper),
        Value::Object(fields) => depth == 0 || fields.values().any(deeper),
        _ => false,
    }
}
