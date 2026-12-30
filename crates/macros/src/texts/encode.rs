//! Encodes one pattern for `texts::pattern` in `kelson_i18n`. Text stands for itself, and
//! control characters below a tab mark what is not text.
//! `messages` uses U+0000 to end each message and U+0007 for a missing translation.

use super::piece::{Piece, Shown};

// The mark before the place of a value.
const VALUE: char = '\u{1}';
// The mark before the place of a value whose digits are grouped.
const GROUPED: char = '\u{2}';
// The mark before the place of the value that chooses, and then the branches: each a key,
// `BRANCH`, its pattern and `END`. The last has no key and takes what the others leave.
const SELECT: char = '\u{3}';
const BRANCH: char = '\u{4}';
const END: char = '\u{5}';
// The mark in place of a place: the pattern after it, up to `END`, is the value.
const TEXT: char = '\u{6}';
// The mark before the letter that stands for a control character below a tab.
const ESCAPE: char = '\u{8}';

// What the letter after `ESCAPE` counts from.
const ESCAPED_FROM: u8 = b'@';

// The place of the first value, above every mark.
const FIRST_PLACE: u32 = 0x20;

// Returns `pieces` as one string.
pub fn pattern(pieces: &[Piece]) -> String {
    let mut text = String::new();
    write(pieces, &mut text);

    text
}

pub fn write(pieces: &[Piece], text: &mut String) {
    for piece in pieces {
        match piece {
            Piece::Literal(literal) => write_literal(literal, text),
            Piece::Value(shown) => {
                text.push(VALUE);
                write_shown(shown, text);
            },
            Piece::Grouped(shown) => {
                text.push(GROUPED);
                write_shown(shown, text);
            },
            Piece::Select { on, branches, rest } => {
                text.push(SELECT);
                write_shown(on, text);
                for (key, pieces) in branches {
                    text.push_str(key);
                    text.push(BRANCH);
                    write(pieces, text);
                    text.push(END);
                }

                text.push(BRANCH);
                write(rest, text);
                text.push(END);
            },
        }
    }
}

// Returns whether `piece` is written without a mark, as words alone are unless one of them is a
// control character below a tab.
pub fn stands_for_itself(piece: &Piece) -> bool {
    matches!(piece, Piece::Literal(literal) if literal.bytes().all(|byte| byte >= b'\t'))
}

fn write_literal(literal: &str, text: &mut String) {
    for c in literal.chars() {
        match u8::try_from(c) {
            Ok(control) if control < b'\t' => {
                text.push(ESCAPE);
                text.push(char::from(ESCAPED_FROM + control));
            },
            _ => text.push(c),
        }
    }
}

fn write_shown(shown: &Shown, text: &mut String) {
    match shown {
        Shown::Field(field) => {
            // A message has far fewer values than there are characters.
            let place = u32::try_from(*field)
                .ok()
                .and_then(|field| char::from_u32(FIRST_PLACE + field));
            text.push(place.unwrap_or(char::REPLACEMENT_CHARACTER));
        },
        Shown::Text(pieces) => {
            text.push(TEXT);
            write(pieces, text);
            text.push(END);
        },
    }
}
