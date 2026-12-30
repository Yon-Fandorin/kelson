use figment::value::{Dict, Empty, Value};
use serde::Deserialize;
use serde_json::value::RawValue;

use super::entries::Entries;
use crate::source::{depth::exceeds_depth, line_index::LineIndex, lines::Lines};

const NUMBER_RANGE: &str = "JSON number out of range";

// Turns the parts of a text into settings and records the line of each.
pub struct Converter<'a> {
    text: &'a str,
    index: LineIndex,
}

impl<'a> Converter<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            index: LineIndex::new(text),
        }
    }

    // Returns the line where `part` starts. It must borrow from the text.
    pub fn line(&self, part: &'a RawValue) -> u32 {
        let start = part.get().as_ptr().addr() - self.text.as_ptr().addr();

        self.index.line(start)
    }

    // Leaves the failing path in place for the file diagnostic.
    pub fn table(
        &self,
        Entries(entries): Entries<'a>,
        path: &mut Vec<String>,
        lines: &mut Lines,
    ) -> Result<Dict, &'static str> {
        let mut fields = Dict::new();
        for (name, value) in entries {
            let key: String = decode(name)?;
            path.push(key.clone());
            let child = lines.child(key.clone(), Some(self.line(name)));
            if fields
                .insert(key, self.value(value, path, child)?)
                .is_some()
            {
                return Err("duplicate key");
            }

            path.pop();
        }

        Ok(fields)
    }

    fn value(
        &self,
        value: &'a RawValue,
        path: &mut Vec<String>,
        lines: &mut Lines,
    ) -> Result<Value, &'static str> {
        let text = value.get();
        if exceeds_depth(path, text.starts_with('[')) {
            return Err("JSON nested too deeply");
        }

        match text.as_bytes() {
            [b'{', ..] => self.table(decode(value)?, path, lines).map(Value::from),
            [b'[', ..] => {
                let mut items = Vec::new();
                for (position, item) in decode::<Vec<&RawValue>>(value)?.into_iter().enumerate() {
                    path.push(position.to_string());
                    let child = lines.child(position.to_string(), Some(self.line(item)));
                    items.push(self.value(item, path, child)?);
                    path.pop();
                }

                Ok(items.into())
            },
            [b'"', ..] => decode::<String>(value).map(Value::from),
            b"null" => Ok(Empty::None.into()),
            b"true" => Ok(true.into()),
            b"false" => Ok(false.into()),
            _ => number(text),
        }
    }
}

// Fails for an escape that stands for no character, which the check of the syntax lets through.
fn decode<'a, T: Deserialize<'a>>(part: &'a RawValue) -> Result<T, &'static str> {
    serde_json::from_str(part.get()).map_err(|_| "invalid JSON")
}

fn number(text: &str) -> Result<Value, &'static str> {
    if text.contains(['.', 'e', 'E']) {
        let float = text.parse::<f64>().ok().filter(|float| float.is_finite());

        return float.map(Value::from).ok_or(NUMBER_RANGE);
    }

    text.parse::<i64>()
        .map(Value::from)
        .or_else(|_| text.parse::<u64>().map(Value::from))
        .map_err(|_| NUMBER_RANGE)
}
