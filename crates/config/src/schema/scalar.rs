use serde_json::{Map, Value, json};

// One whole reference, which a number or boolean field decodes.
const WHOLE_REFERENCE: &str = r"^\$\{[\s\S]*\}$";

// A reference anywhere in the text. An even run of `$` before `{` writes literal text instead.
pub const HELD_REFERENCE: &str = r"(^|[^$])(\$\$)*\$\{[\s\S]*\}";

// Keywords that make a schema a combination of others.
const COMBINATORS: [&str; 4] = ["$ref", "allOf", "anyOf", "oneOf"];

// Keywords that keep a string schema from taking every string.
const STRING_LIMITS: [&str; 6] = [
    "const",
    "enum",
    "format",
    "maxLength",
    "minLength",
    "pattern",
];

// Returns the reference that a single value has to take as well. A table, an array, a
// combination of schemas and a value that takes every string need none.
pub fn missing_reference(node: &Map<String, Value>) -> Option<&'static str> {
    if COMBINATORS
        .iter()
        .any(|keyword| node.contains_key(*keyword))
    {
        return None;
    }

    if node.contains_key("type") && !has_type(node, "string") {
        let is_scalar = ["boolean", "integer", "number"]
            .iter()
            .any(|name| has_type(node, name));

        is_scalar.then_some(WHOLE_REFERENCE)
    } else {
        let is_limited = STRING_LIMITS
            .iter()
            .any(|keyword| node.contains_key(*keyword));

        is_limited.then_some(HELD_REFERENCE)
    }
}

pub fn add_reference(node: &mut Map<String, Value>, reference: &str) {
    // A plain number or boolean only needs `string` among its types, the shape that the schema of
    // Docker Compose uses. `pattern` applies to strings and the range to numbers.
    let is_plain = reference == WHOLE_REFERENCE
        && !["const", "enum"]
            .iter()
            .any(|keyword| node.contains_key(*keyword));
    if is_plain && let Some(types) = node.get_mut("type") {
        match types {
            Value::Array(names) => names.push("string".into()),
            name => *name = json!([name.take(), "string"]),
        }

        node.insert("pattern".to_owned(), reference.into());

        return;
    }

    // The type and the limits on a string move into a branch of their own, so that a reference
    // does not have to meet them. A range stays, because it applies only to numbers.
    let limits: Map<String, Value> = STRING_LIMITS
        .iter()
        .chain(&["type"])
        .filter_map(|keyword| node.remove_entry(*keyword))
        .collect();
    let branches = json!([limits, { "type": "string", "pattern": reference }]);
    node.insert("anyOf".to_owned(), branches);
}

pub fn takes_any_string(node: &Map<String, Value>) -> bool {
    let is_narrowed = COMBINATORS
        .iter()
        .chain(&STRING_LIMITS)
        .any(|keyword| node.contains_key(*keyword));

    !is_narrowed && (!node.contains_key("type") || has_type(node, "string"))
}

fn has_type(node: &Map<String, Value>, name: &str) -> bool {
    match node.get("type") {
        Some(Value::Array(names)) => names.iter().any(|other| other == name),
        other => other.is_some_and(|other| other == name),
    }
}
