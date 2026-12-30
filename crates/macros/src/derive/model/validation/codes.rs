//! Resolves error codes and their constant names, and rejects invalid or duplicate ones.

use std::collections::HashSet;

use proc_macro2::Span;
use syn::{Ident, LitStr, ext::IdentExt};

use super::super::{super::names, Spec, Variant, diagnostics::Errors};

pub fn resolve_prefix(explicit: Option<&LitStr>, ident: &Ident) -> syn::Result<String> {
    let Some(lit) = explicit else {
        return names::prefix_of(&ident.unraw().to_string()).ok_or_else(|| {
            syn::Error::new(
                ident.span(),
                "a type named `Error` needs `#[error(prefix = \"...\")]` to build its codes",
            )
        });
    };

    let value = lit.value();
    if !is_valid_code(&value) {
        return Err(syn::Error::new(
            lit.span(),
            "a prefix uses ASCII letters, digits, and `_`, with single dots or hyphens between segments",
        ));
    }

    Ok(value)
}

// Resolves the machine code of a variant or struct. It validates the explicit
// `code = ".."` when supplied. Otherwise it validates the code derived from the enum's configured
// or default prefix and the variant name. Structs require an explicit code. The `kelson.` prefix
// is reserved.
pub fn resolve_code(
    explicit: Option<LitStr>,
    derived: Option<String>,
    attr_span: Span,
) -> syn::Result<String> {
    let invalid_code = "a code contains ASCII letters, digits, and `_`, with optional single \
                        dots or hyphens between segments starting with a letter or digit";
    let code = match (explicit, derived) {
        (Some(lit), _) => {
            let value = lit.value();
            if !is_valid_code(&value) {
                return Err(syn::Error::new(lit.span(), invalid_code));
            }

            value
        },
        (None, Some(derived)) => {
            if !is_valid_code(&derived) {
                return Err(syn::Error::new(
                    attr_span,
                    format!(
                        "the code built from the names, `{derived}`, is not valid; add \
                         `code = \"...\"`. {invalid_code}"
                    ),
                ));
            }

            derived
        },
        (None, None) => {
            return Err(syn::Error::new(
                attr_span,
                "a struct error needs `code = \"...\"`, such as `code = \"config.invalid\"`",
            ));
        },
    };

    if code.starts_with("kelson.") {
        return Err(syn::Error::new(
            attr_span,
            "the `kelson.` prefix is reserved for kelson",
        ));
    }

    Ok(code)
}

// Returns whether `code` is a valid error code. This check mirrors
// `kelson_error::is_valid_code`.
fn is_valid_code(code: &str) -> bool {
    let mut needs_alphanumeric = true;
    for byte in code.bytes() {
        if byte.is_ascii_alphanumeric() {
            needs_alphanumeric = false;
        } else if byte == b'_' && !needs_alphanumeric {
            continue;
        } else if matches!(byte, b'.' | b'-') && !needs_alphanumeric {
            needs_alphanumeric = true;
        } else {
            return false;
        }
    }

    !needs_alphanumeric
}

// Returns the name of the error code constant for a variant, adding `_CODE` when the name would
// equal the variant's own name, because Rust resolves a variant such as `DB` before a constant
// `DB`.
pub fn code_constant(ident: Option<&Ident>, span: Span) -> Ident {
    let Some(ident) = ident else {
        return Ident::new("CODE", span);
    };

    let name = ident.unraw().to_string();
    let mut constant = names::snake_case(&name).to_uppercase();
    if constant == name {
        constant.push_str("_CODE");
    }

    Ident::new(&constant, ident.span())
}

// Checks normal variants for duplicate codes and constants. Constant names
// are checked against all variant names, including transparent ones.
pub fn check_unique_codes(variants: &[Variant]) -> syn::Result<()> {
    let variant_names: HashSet<_> = variants
        .iter()
        .filter_map(|variant| variant.ident.as_ref())
        .map(|ident| ident.unraw().to_string())
        .collect();
    let mut constants = HashSet::new();
    let mut codes = HashSet::new();
    let mut errors = Errors::default();

    for variant in variants {
        let Spec::Normal(normal) = &variant.spec else {
            continue;
        };

        let constant = normal.constant.to_string();
        if variant_names.contains(&constant) {
            errors.push(syn::Error::new(
                normal.constant.span(),
                format!("code constant `{constant}` conflicts with a variant; rename one of the variants"),
            ));
        } else if !constants.insert(constant) {
            errors.push(syn::Error::new(
                normal.constant.span(),
                format!(
                    "another variant also becomes the code constant `{}`; rename one of them",
                    normal.constant
                ),
            ));
        }

        if !codes.insert(normal.code.as_str()) {
            errors.push(syn::Error::new(
                variant.span,
                format!(
                    "code `{}` is already used by another variant; give one of them \
                     `code = \"..\"`",
                    normal.code
                ),
            ));
        }
    }

    errors.finish()
}

#[cfg(test)]
mod tests;
