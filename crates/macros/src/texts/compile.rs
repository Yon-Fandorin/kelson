//! Resolves the messages of a language as far as its files decide them: references and terms are
//! put in place, and a select that the files decide keeps one branch. What is left is text, the
//! values of the caller and the selects on those. A message means here what `fluent-bundle` 0.16
//! makes of it, except that plural categories follow CLDR 48.

mod compiler;
mod inline;
mod language;
mod operand;
mod select;

pub use self::language::languages;
