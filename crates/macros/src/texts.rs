//! Expands `texts!` of `kelson-i18n`, which generates the `Text` enum from `.ftl` files.

mod branches;
mod check;
mod cldr;
mod compare;
mod compile;
mod documentation;
mod emit;
mod encode;
mod expand;
mod function;
mod input;
mod messages;
mod number;
mod piece;
mod plural;
mod problems;
mod source;
mod tag;
mod translation;
mod variants;

pub use self::expand::expand;
