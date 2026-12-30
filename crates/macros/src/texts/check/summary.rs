//! What a pattern needs of the text that shows it, and how the needs of its parts add up.

use std::{
    collections::{BTreeMap, BTreeSet},
    ptr,
};

use super::term::Reads;

// The values that the caller fills into one text.
pub type Values<'a> = BTreeMap<&'a str, ValueUse<'a>>;

// How a text uses one of its values. Each field holds the part of a file that first does so.
#[derive(Clone, Copy)]
pub struct ValueUse<'a> {
    pub at: &'a str,
    // Chooses a branch by count, or goes to `NUMBER`.
    pub number: Option<&'a str>,
    // Chooses a branch by name.
    pub name: Option<&'a str>,
}

// What one pattern adds to the text that shows it.
#[derive(Clone, Default)]
pub struct Summary<'a> {
    // The placeables Fluent resolves for it, counting only the longest branch of a select.
    pub placeables: usize,
    pub values: Values<'a>,
    pub referenced: BTreeSet<&'a str>,
    // Whether the walk found a mistake in it.
    pub faulty: bool,
    // Inside a term, what it reads of its arguments.
    pub reads: Reads<'a>,
    // Whether it calls a term.
    pub calls: bool,
    // Inside a term, an argument that the term is not passed and that chooses a branch.
    pub open: Option<&'a str>,
}

impl Summary<'_> {
    // Adds what `other` needs, but not its placeables, which the caller counts.
    pub fn need(&mut self, other: Self) {
        for (name, value) in other.values {
            let merged = self.values.entry(name).or_insert(value);
            merged.number = merged.number.or(value.number);
            merged.name = merged.name.or(value.name);
        }

        self.referenced.extend(other.referenced);
        self.faulty |= other.faulty;
        for (name, selects) in other.reads {
            let read = self.reads.entry(name).or_default();
            // Each reference to a message brings its selects again, so a chain of messages that
            // each show the next in two branches would double the list at every step.
            for select in selects {
                if !read.iter().any(|&one| ptr::eq(one, select)) {
                    read.push(select);
                }
            }
        }

        self.calls |= other.calls;
        self.open = self.open.or(other.open);
    }
}

#[cfg(test)]
mod tests;
