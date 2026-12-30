use figment::value::{Dict, Value};
use toml::de::{DeTable, DeValue};

use super::nesting::TOO_DEEP;
use crate::source::{depth::exceeds_depth, line_index::LineIndex, lines::Lines};

const NUMBER_RANGE: &str = "TOML number out of range";

// Leaves the failing path in place for the file diagnostic.
pub fn table_values(
    table: DeTable<'_>,
    path: &mut Vec<String>,
    index: &LineIndex,
    lines: &mut Lines,
) -> Result<Dict, &'static str> {
    let mut fields = Dict::new();
    for (key, value) in table {
        let line = index.line(key.span().start);
        let key = key.into_inner().into_owned();
        path.push(key.clone());
        let child = lines.child(key.clone(), Some(line));
        fields.insert(key, toml_value(value.into_inner(), path, index, child)?);
        path.pop();
    }

    Ok(fields)
}

fn toml_value(
    value: DeValue<'_>,
    path: &mut Vec<String>,
    index: &LineIndex,
    lines: &mut Lines,
) -> Result<Value, &'static str> {
    // The resolved path includes table headers.
    if exceeds_depth(path, matches!(value, DeValue::Array(_))) {
        return Err(TOO_DEEP);
    }

    match value {
        DeValue::String(text) => Ok(text.into_owned().into()),
        DeValue::Integer(number) => i64::from_str_radix(number.as_str(), number.radix())
            .map_err(|_| NUMBER_RANGE)
            .map(Value::from),
        DeValue::Float(number) => {
            let float = number.as_str().parse::<f64>().map_err(|_| NUMBER_RANGE)?;
            if float.is_infinite() && !number.as_str().contains("inf") {
                return Err(NUMBER_RANGE);
            }

            Ok(float.into())
        },
        DeValue::Boolean(flag) => Ok(flag.into()),
        // Serde represents a TOML datetime as a table, which would merge with earlier fields.
        DeValue::Datetime(date) => Ok(date.to_string().into()),
        DeValue::Array(values) => {
            let mut items = Vec::new();
            for (position, value) in values.into_iter().enumerate() {
                path.push(position.to_string());
                let child = lines.child(position.to_string(), Some(index.line(value.span().start)));
                items.push(toml_value(value.into_inner(), path, index, child)?);
                path.pop();
            }

            Ok(items.into())
        },
        DeValue::Table(table) => table_values(table, path, index, lines).map(Value::from),
    }
}
