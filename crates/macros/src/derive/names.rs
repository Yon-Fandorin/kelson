//! Derives Rust names and error code prefixes.

// Converts `PaymentGatewayError` or `HostIdUnreadable` to `payment_gateway_error` or
// `host_id_unreadable`. Runs of capitals stay together (`HTTPServer` becomes `http_server`), and
// a digit stays with the letters before it (`V2Missing` becomes `v2_missing`).
pub fn snake_case(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (index, &c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() && index > 0 {
            let previous = chars[index - 1];
            let next_is_lower = chars.get(index + 1).is_some_and(char::is_ascii_lowercase);
            if previous.is_ascii_lowercase()
                || previous.is_ascii_digit()
                || (previous.is_ascii_uppercase() && next_is_lower)
            {
                out.push('_');
            }
        }

        out.push(c.to_ascii_lowercase());
    }

    out
}

// Builds the default code prefix by dropping a trailing `Error` and converting the type name
// to snake case. Returns `None` for a type named just `Error`.
pub fn prefix_of(type_name: &str) -> Option<String> {
    let stem = type_name.strip_suffix("Error").unwrap_or(type_name);

    if stem.is_empty() {
        None
    } else {
        Some(snake_case(stem))
    }
}

const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "dyn", "else", "enum", "extern", "false",
    "fn", "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "static", "struct", "trait", "true", "type", "unsafe", "use", "where",
    "while", "abstract", "become", "box", "do", "final", "macro", "override", "priv", "try",
    "typeof", "unsized", "virtual", "yield",
];

// Returns a function name for `snake`, using a raw identifier for keywords. `self`,
// `super`, and `crate` cannot be raw identifiers, so they get a trailing `_`.
pub fn function_name(snake: &str) -> syn::Ident {
    let span = proc_macro2::Span::call_site();

    match snake {
        "self" | "super" | "crate" => syn::Ident::new(&format!("{snake}_"), span),
        word if KEYWORDS.contains(&word) => syn::Ident::new_raw(word, span),
        word => syn::Ident::new(word, span),
    }
}

#[cfg(test)]
mod tests;
