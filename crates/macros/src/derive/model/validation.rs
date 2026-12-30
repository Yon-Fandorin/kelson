//! Validates error codes, field markers, message templates and transparent variants.

mod codes;
mod markers;
mod templates;
mod transparent;

pub use self::{
    codes::{check_unique_codes, code_constant, resolve_code, resolve_prefix},
    markers::check_markers,
    templates::check_templates,
    transparent::check_transparent,
};
