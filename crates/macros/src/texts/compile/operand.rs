//! The value of an inline expression and the pieces that show it.

use crate::texts::{
    number::Number,
    piece::{Piece, Shown, push},
};

// The value of an expression, as far as the files decide it.
#[derive(Clone)]
pub enum Operand {
    Number(Number),
    Text(Vec<Piece>),
    // The value of the caller at this place.
    Field(usize),
    // What `NUMBER` groups while the program runs.
    Grouped(Shown),
    // An argument that a term call does not pass, which takes the default branch.
    Missing,
}

// Returns the pieces that show `operand`.
pub fn shown(operand: Operand) -> Vec<Piece> {
    match operand {
        Operand::Number(number) => vec![Piece::Literal(number.text)],
        Operand::Text(pieces) => pieces,
        Operand::Field(field) => vec![Piece::Value(Shown::Field(field))],
        Operand::Grouped(shown) => vec![Piece::Grouped(shown)],
        // The checks refuse a missing value that is shown.
        Operand::Missing => Vec::new(),
    }
}

// Returns a text that shows one value of the caller and nothing else as that value, so that the
// value keeps its name in the parts of a text. The values of a text are strings and integers,
// which are grouped alike either way. An argument of an error may have a fraction, which is not.
pub fn lone_value(operand: Operand) -> Operand {
    if let Operand::Text(pieces) = &operand
        && let [Piece::Value(Shown::Field(field)) | Piece::Grouped(Shown::Field(field))] =
            pieces.as_slice()
    {
        return Operand::Field(*field);
    }

    operand
}

// Returns `operand` as `NUMBER` with `useGrouping: "true"` returns it.
pub fn grouped(operand: Operand) -> Operand {
    match operand {
        Operand::Number(ref number) => with_commas(&number.text, true).map_or(operand, literal),
        Operand::Text(pieces) => match written(&pieces) {
            Some(text) => with_commas(&text, false).map_or(Operand::Text(pieces), literal),
            None => Operand::Grouped(Shown::Text(pieces)),
        },
        Operand::Field(field) => Operand::Grouped(Shown::Field(field)),
        // Grouping what is grouped changes nothing, since it is no longer digits alone.
        Operand::Grouped(_) | Operand::Missing => operand,
    }
}

// Returns `text` with a comma every three digits, or `None` if that writes none or `text` is not
// such digits. The digits after the point of a `number` stay as they are, and any other text must
// be digits alone, after a sign. `kelson_i18n` groups the values of the caller the same way.
fn with_commas(text: &str, number: bool) -> Option<String> {
    const DIGITS_PER_GROUP: usize = 3;

    let (sign, unsigned) = text.split_at(usize::from(text.starts_with(['-', '+'])));
    let digits = match unsigned.split_once('.') {
        Some((whole, _)) if number => whole,
        _ => unsigned,
    };

    if digits.len() <= DIGITS_PER_GROUP || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    let mut written = String::with_capacity(text.len() + digits.len() / DIGITS_PER_GROUP);
    written.push_str(sign);
    for (index, digit) in digits.char_indices() {
        if index > 0 && (digits.len() - index).is_multiple_of(DIGITS_PER_GROUP) {
            written.push(',');
        }

        written.push(digit);
    }

    written.push_str(&unsigned[digits.len()..]);

    Some(written)
}

// Returns the text of `pieces` if the files write all of it.
pub fn written(pieces: &[Piece]) -> Option<String> {
    match pieces {
        [] => Some(String::new()),
        [Piece::Literal(text)] => Some(text.clone()),
        _ => None,
    }
}

// Returns a text that the files write.
pub fn literal(text: String) -> Operand {
    let mut pieces = Vec::new();
    push(&mut pieces, Piece::Literal(text));

    Operand::Text(pieces)
}
