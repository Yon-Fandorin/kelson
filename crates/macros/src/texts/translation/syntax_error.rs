//! Reports Fluent syntax errors at their source locations.

use std::{borrow::Cow, ops::Range};

use fluent_syntax::parser::{self, ErrorKind, ParserError};

use crate::texts::source::File;

// Returns one line for a syntax error: the entry it is in, the line where that starts and what
// the parser expected. Spaces at the end of a file are no mistake in Fluent, which the parser
// reports all the same.
pub fn syntax_error(file: &File, error: &ParserError) -> Option<String> {
    let entry = error.slice.clone().unwrap_or_else(|| error.pos.clone());
    let rest = file.text.get(entry.start..).unwrap_or_default();
    if rest
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\r' | b'\n'))
    {
        return None;
    }

    if let Some(line) = tab_line(file, &entry) {
        return Some(format!(
            "{}:{line}: a tab starts this line, and Fluent indents with spaces only; replace the \
             tab with spaces",
            file.shown
        ));
    }

    let start = entry.start + rest.len() - rest.trim_start().len();
    let line = file.line(start);
    // The entry did not parse, so its name ends where one would. A line that starts with `=` has
    // none, and shows what it starts with.
    let word = rest.split_whitespace().next().unwrap_or_default();
    let key = word
        .split('=')
        .next()
        .filter(|key| !key.is_empty())
        .unwrap_or(word);
    // An entry that did not parse may start at one of its attributes.
    if !is_key(key.strip_prefix('.').unwrap_or(key)) {
        return Some(format!(
            "{}:{line}: `{key}` is not a key: a key starts with an ASCII letter and holds only \
             ASCII letters, digits, `-` and `_`",
            file.shown
        ));
    }

    // Report an attribute error at its position in the file.
    let mut error = error.clone();
    if key.starts_with('.')
        && let Some(found) = file
            .text
            .get(start + 1..entry.end)
            .and_then(attribute_error)
    {
        let place = start + 1 + found.pos.start;
        error.kind = found.kind;
        error.pos = place..place + found.pos.len();
    }

    let problem = match &error.kind {
        // The line breaks that it names would break the message apart.
        ErrorKind::ExpectedCharRange { range } if range.contains('\n') => {
            "expected a new line".to_owned()
        },
        ErrorKind::ExpectedToken('=') => {
            format!(
                "{error}; a message is `key = value`, and a line that continues one is indented"
            )
        },
        _ => error.to_string(),
    };

    // Report a line only within this entry. A later position belongs to the next entry.
    let found = file.line(error.pos.start);
    let inside = error.pos.start < entry.end && found != line;
    let on_line = if inside {
        format!(" on line {found}")
    } else {
        String::new()
    };

    // A message of the parser may hold what it read, line breaks too.
    let problem = problem.replace('\r', "\\r").replace('\n', "\\n");

    Some(format!(
        "{}:{line}: syntax error in `{key}`{on_line}: {problem}",
        file.shown
    ))
}

// Returns the first line of the lines of `entry` that a tab starts. Fluent does not read a tab
// as indentation, and reports what follows from that.
fn tab_line(file: &File, entry: &Range<usize>) -> Option<usize> {
    let from = file
        .text
        .get(..entry.start)
        .and_then(|before| before.rfind('\n'))
        .map_or(0, |newline| newline + 1);
    let lines = file.text.get(from..entry.end)?;
    let index = lines.lines().position(|line| line.starts_with('\t'))?;

    Some(file.line(from) + index)
}

// Returns whether `key` is a name that Fluent gives a message or a term.
fn is_key(key: &str) -> bool {
    let name = key.strip_prefix('-').unwrap_or(key);

    name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

// Returns why the attribute whose name starts `text` did not parse, at its place in `text`. The
// parser drops such an attribute and reports its line as an entry, so read it as a message.
fn attribute_error(text: &str) -> Option<ParserError> {
    let message = safe_to_check(text);
    let (_, errors) = parser::parse_runtime(message.as_ref()).err()?;

    errors.into_iter().next()
}

// Returns `text`, or a copy with one ASCII byte for each of its bytes if reading it could panic.
// fluent-syntax 0.12 slices through a UTF-8 character when it reports a bad Unicode escape.
pub fn safe_to_check(text: &str) -> Cow<'_, str> {
    if text.is_ascii() || !(text.contains(r"\u") || text.contains(r"\U")) {
        return Cow::Borrowed(text);
    }

    let ascii = text
        .bytes()
        .map(|byte| {
            if byte.is_ascii() {
                char::from(byte)
            } else {
                '?'
            }
        })
        .collect();

    Cow::Owned(ascii)
}
