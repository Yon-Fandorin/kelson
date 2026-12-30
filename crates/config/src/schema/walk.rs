use std::collections::BTreeSet;

use schemars::Schema;
use serde_json::{Map, Value, json};

use super::scalar::{HELD_REFERENCE, add_reference, missing_reference, takes_any_string};

/// Makes every number, boolean and restricted string in `schema` take a reference too.
pub fn accept_references(schema: &mut Schema) {
    if let Some(node) = schema.as_object_mut() {
        widen(node, &[]);
    }
}

// Only the keywords that describe a value are followed. A reference added under `not` would be
// rejected, and map keys under `propertyNames` are never replaced.
fn widen(node: &mut Map<String, Value>, tags: &[String]) {
    for (keyword, value) in node.iter_mut() {
        match (keyword.as_str(), value) {
            ("properties", Value::Object(properties)) => {
                for (name, property) in properties.iter_mut() {
                    if !tags.contains(name) {
                        widen_value(property);
                    }
                }
            },
            ("definitions" | "patternProperties", Value::Object(schemas)) => {
                schemas.values_mut().for_each(widen_value);
            },
            ("allOf" | "items", Value::Array(schemas)) => {
                schemas.iter_mut().for_each(widen_value);
            },
            ("additionalProperties" | "items", schema) => widen_value(schema),
            ("anyOf", Value::Array(branches)) => widen_choice(branches, &[]),
            ("oneOf", Value::Array(branches)) => {
                let tags = find_tags(branches);
                widen_choice(branches, &tags);
            },
            _ => {},
        }
    }

    if let Some(reference) = missing_reference(node) {
        add_reference(node, reference);
    }
}

fn widen_value(value: &mut Value) {
    if let Some(node) = value.as_object_mut() {
        widen(node, &[]);
    }
}

// The values of a choice, such as documented enum names, get one more branch for a reference.
// Widening each of them would make a reference match several branches of a `oneOf`.
fn widen_choice(branches: &mut Vec<Value>, tags: &[String]) {
    let mut missing = None;
    let mut takes_every_string = false;
    for branch in branches.iter_mut().filter_map(Value::as_object_mut) {
        takes_every_string |= takes_any_string(branch);
        match missing_reference(branch) {
            Some(reference) if missing != Some(HELD_REFERENCE) => missing = Some(reference),
            Some(_) => {},
            None => widen(branch, tags),
        }
    }

    if !takes_every_string && let Some(reference) = missing {
        branches.push(json!({ "type": "string", "pattern": reference }));
    }
}

// Returns the tags of a `oneOf`, the properties that every branch fixes to a `const` of its own.
// A reference there would match several branches, so the `oneOf` would fail.
fn find_tags(branches: &[Value]) -> Vec<String> {
    let is_tag = |name: &String| {
        let constants: Option<BTreeSet<&str>> = branches
            .iter()
            .map(|branch| branch.get("properties")?.get(name)?.get("const")?.as_str())
            .collect();

        // A `oneOf` of one branch selects nothing, so it has no tag.
        branches.len() > 1 && constants.is_some_and(|constants| constants.len() == branches.len())
    };

    let properties = branches
        .first()
        .and_then(|branch| branch.get("properties")?.as_object());

    properties
        .into_iter()
        .flat_map(Map::keys)
        .filter(|name| is_tag(name))
        .cloned()
        .collect()
}
