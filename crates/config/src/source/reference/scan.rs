use std::iter;

use super::Rejection;

// Tells whether all of `text` is one reference, so that a number or boolean field may read what
// replaces it.
pub fn is_single(text: &str) -> bool {
    text.strip_prefix("${")
        .and_then(split_at_closing_brace)
        .is_some_and(|(_, after)| after.is_empty())
}

// Copies `text`, replacing each reference with what `replace` returns for its body.
pub fn scan(
    mut text: &str,
    mut replace: impl FnMut(&str) -> Result<String, Rejection>,
) -> Result<String, Rejection> {
    let mut result = String::new();
    while let Some((prefix, rest)) = text.split_once("${") {
        // In the run of `$` before `{`, each pair stands for one `$`. A `$` left over starts a
        // reference, and without one the brace is ordinary text.
        let before = prefix.trim_end_matches('$');
        let dollars = prefix.len() - before.len() + 1;
        result.push_str(before);
        result.extend(iter::repeat_n('$', dollars / 2));
        if dollars.is_multiple_of(2) {
            result.push('{');
            text = rest;
            continue;
        }

        let (body, suffix) = split_at_closing_brace(rest).ok_or("unterminated reference")?;
        result.push_str(&replace(body)?);
        text = suffix;
    }

    result.push_str(text);

    Ok(result)
}

// Splits around the `}` that closes a reference, pairing every `{` and `}` inside it.
fn split_at_closing_brace(text: &str) -> Option<(&str, &str)> {
    let mut open = 0_usize;
    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b'{' => open += 1,
            b'}' if open == 0 => return Some((&text[..index], &text[index + 1..])),
            b'}' => open -= 1,
            _ => {},
        }
    }

    None
}
