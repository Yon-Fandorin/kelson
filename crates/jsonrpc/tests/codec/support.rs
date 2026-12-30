use kelson_jsonrpc::{
    RawJson,
    serde_json::{self, Value},
};

// Content of a message that holds `value`.
pub fn raw(value: Value) -> RawJson {
    RawJson::new(&value).unwrap()
}

// Arrays nested `depth` deep, read as text. `RawJson::new` refuses the deepest of these.
pub fn arrays(depth: usize) -> RawJson {
    serde_json::from_str(&format!("{}{}", "[".repeat(depth), "]".repeat(depth))).unwrap()
}

// Content with numbers that are out of range. `arbitrary_precision` keeps them, so they are
// left out with it.
pub fn huge_numbers<'a>() -> impl Iterator<Item = &'a str> {
    ["[1e400]", r#"{"a":[{"b":-1e400}]}"#]
        .into_iter()
        .filter(|content| serde_json::from_str::<Value>(content).is_err())
}
