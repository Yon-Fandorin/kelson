//! Expands `#[derive(Event)]`, `#[derive(Command)]`, and `#[derive(Request)]`.

mod generate;
mod kind;
mod options;
mod route;

pub use self::{generate::expand, kind::Kind};
