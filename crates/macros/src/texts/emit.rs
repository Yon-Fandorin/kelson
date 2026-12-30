//! Generates the code of `texts!`: the functions that give the translations of its languages, what
//! `assert_catalog!` checks and, through `text` and `fixed`, the `Text` enum and `Fixed`.

mod catalog;
mod fixed;
mod language;
mod lints;
mod module;
mod text;

pub use self::{
    language::{ErrorText, Language},
    module::emit,
};
