//! The plural rules of CLDR: read from its data, applied to the numbers that the files write and
//! written as the function that applies them while the program runs.

mod read;
mod rule;

pub use self::rule::Rule;

#[cfg(test)]
mod tests;
