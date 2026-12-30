//! Reads the error code style from the package manifest.

use std::{env, fs};

use proc_macro2::Span;

use super::code_style::CodeStyle;

impl CodeStyle {
    pub fn from_manifest(span: Span) -> syn::Result<Self> {
        let path = env::var_os("CARGO_MANIFEST_PATH")
            .ok_or_else(|| syn::Error::new(span, "CARGO_MANIFEST_PATH is unavailable"))?;
        let source = fs::read_to_string(&path).map_err(|error| {
            syn::Error::new(span, format!("cannot read package manifest: {error}"))
        })?;

        Self::from_source(&source, span)
    }

    fn from_source(source: &str, span: Span) -> syn::Result<Self> {
        let manifest = toml::de::DeTable::parse(source)
            .map_err(|error| syn::Error::new(span, format!("invalid package manifest: {error}")))?
            .into_inner();
        let mut table = &manifest;
        for key in ["package", "metadata", "kelson", "errors"] {
            let Some(value) = table.get(key) else {
                return Ok(Self::default());
            };

            table = value.get_ref().as_table().ok_or_else(|| {
                syn::Error::new(span, format!("package metadata `{key}` must be a table"))
            })?;
        }

        let Some(value) = table.get("code-style") else {
            return Ok(Self::default());
        };

        let name = value
            .get_ref()
            .as_str()
            .ok_or_else(|| syn::Error::new(span, "error code-style must be a string"))?;

        Self::parse(name, span)
    }
}

#[cfg(test)]
mod tests;
