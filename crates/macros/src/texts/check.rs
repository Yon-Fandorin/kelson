//! Walks the patterns of one language: their references, the values they need, what terms get
//! and Fluent's limits. Every branch is checked, even one that no count reaches. The walk goes on
//! after a mistake, so that a variant keeps its other values and its uses compile.

mod fault;
mod language;
mod matching;
mod reference;
mod select;
mod summary;
mod term;
mod walk;

pub use self::{
    language::{ErrorUse, Usage, translation},
    summary::ValueUse,
};
