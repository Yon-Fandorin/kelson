//! Packs messages into the string that `kelson_i18n` indexes in `texts::translations`.

use std::collections::BTreeSet;

use super::{
    encode::{stands_for_itself, write},
    piece::Piece,
};

// The mark that ends each message of `Messages`.
const NEXT: char = '\0';

// All of a message that the language does not have.
const MISSING: char = '\u{7}';

// Every how many messages the start of one is listed. A longer stride makes a smaller program and
// a slower search.
const STRIDE: usize = 4;

// Messages as one string, and where every `STRIDE`th starts in it.
#[derive(Default)]
pub struct Messages {
    pub text: String,
    pub starts: Vec<u32>,
    count: usize,
    // The places of the messages that hold a mark, which `kelson_i18n` cannot lend as they are.
    marked: BTreeSet<usize>,
}

impl Messages {
    // Adds the next message, or notes that the language does not have it.
    pub fn push(&mut self, pieces: Option<&[Piece]>) {
        if self.count.is_multiple_of(STRIDE) {
            // A program cannot hold a text of 4 GiB.
            self.starts
                .push(u32::try_from(self.text.len()).unwrap_or(u32::MAX));
        }

        if pieces.is_some_and(|pieces| !pieces.iter().all(stands_for_itself)) {
            self.marked.insert(self.count);
        }

        self.count += 1;

        match pieces {
            Some(pieces) => write(pieces, &mut self.text),
            None => self.text.push(MISSING),
        }

        self.text.push(NEXT);
    }

    // Returns whether `kelson_i18n` can lend the message at `index` as the program holds it. One
    // that the language lacks does not stand in the way, since another language stands in.
    pub fn lendable(&self, index: usize) -> bool {
        !self.marked.contains(&index)
    }
}
