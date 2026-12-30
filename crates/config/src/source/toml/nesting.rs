use toml_parser::{
    ParseError, Source,
    parser::{Event, EventKind, RecursionGuard, parse_document},
};

use crate::source::depth::MAX_KEY_DEPTH;

pub const TOO_DEEP: &str = "TOML nested too deeply";

// Dotted keys inside inline tables can multiply the parser's separate limits for
// key length and bracket depth. Count them together before building a recursive tree. An error
// comes with the offset where it is, if the parser gives one.
pub fn check_nesting(text: &str) -> Result<(), (&'static str, Option<usize>)> {
    let tokens = Source::new(text).lex().into_vec();
    let mut parents = Vec::new();
    let mut depth = 0;
    let mut exceeded = None;
    let mut count = |event: Event| {
        match event.kind() {
            EventKind::SimpleKey => depth += 1,
            EventKind::ArrayOpen => {
                depth += 1;
                parents.push(depth);
            },
            EventKind::InlineTableOpen => parents.push(depth),
            EventKind::ArrayClose | EventKind::InlineTableClose => {
                parents.pop();
            },
            EventKind::ValueSep => depth = parents.last().copied().unwrap_or_default(),
            EventKind::Newline if parents.is_empty() => depth = 0,
            _ => {},
        }

        if depth > MAX_KEY_DEPTH {
            exceeded.get_or_insert(event.span().start());
        }
    };

    let mut guard = RecursionGuard::new(&mut count, MAX_KEY_DEPTH as u32);
    let mut error: Option<ParseError> = None;
    parse_document(&tokens, &mut guard, &mut error);

    if let Some(offset) = exceeded {
        return Err((TOO_DEEP, Some(offset)));
    }

    if let Some(error) = error {
        let offset = error.unexpected().map(|span| span.start());

        return Err(("invalid TOML", offset));
    }

    Ok(())
}
