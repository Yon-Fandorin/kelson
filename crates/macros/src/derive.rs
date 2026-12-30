//! Expansion of `#[derive(Error)]`.

mod code_style;
mod emit;
mod expand;
mod manifest;
mod model;
mod names;
mod template;

pub use self::expand::expand;

#[cfg(test)]
mod tests;
