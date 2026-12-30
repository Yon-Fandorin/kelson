pub const MAX_KEY_DEPTH: usize = 32;

// Tells whether a value at `path` nests deeper than a setting may. Even an empty array adds a
// level.
pub fn exceeds_depth(path: &[String], is_array: bool) -> bool {
    path.len() + usize::from(is_array) > MAX_KEY_DEPTH
}
