//! Widens a generated JSON Schema to take `${ }` references where a load replaces them.

mod scalar;
mod walk;

pub use self::walk::accept_references;
