//! What a compiled message is made of.

// A piece of a message in which nothing is left for the files to decide.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    // Text that stands for itself.
    Literal(String),
    // What is shown as it is.
    Value(Shown),
    // What is shown with a comma every three digits, if it has more.
    Grouped(Shown),
    // Branches, of which a value chooses one while the program runs.
    Select {
        on: Shown,
        // The key and pieces of each branch, in the order of the file, but the default where no
        // later branch could take a number that its key takes.
        branches: Vec<(String, Vec<Piece>)>,
        rest: Vec<Piece>,
    },
}

// What a piece shows or chooses by.
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    // The value of the caller at this place.
    Field(usize),
    // What these pieces spell, which chooses by name only.
    Text(Vec<Piece>),
}

// Adds `piece`, joining it to a literal before it.
pub fn push(pieces: &mut Vec<Piece>, piece: Piece) {
    match (pieces.last_mut(), piece) {
        (Some(Piece::Literal(before)), Piece::Literal(text)) => before.push_str(&text),
        (_, Piece::Literal(text)) if text.is_empty() => {},
        (_, piece) => pieces.push(piece),
    }
}
