//! Normalizes the language tags in macro arguments and translation folder names.

// Returns `tag` as `kelson_i18n::Language` spells it, such as `pt-BR` for `pt_br`, or `None` if
// `kelson_i18n` does not read it.
pub fn usual_spelling(tag: &str) -> Option<String> {
    let alphabetic = |subtag: &str| subtag.bytes().all(|byte| byte.is_ascii_alphabetic());
    let mut subtags = tag.split(['-', '_']).peekable();

    let language = subtags
        .next()
        .filter(|subtag| matches!(subtag.len(), 2 | 3 | 5..=8) && alphabetic(subtag))?;
    let mut usual = language.to_ascii_lowercase();

    if let Some(script) = subtags.next_if(|subtag| subtag.len() == 4 && alphabetic(subtag)) {
        usual.push('-');
        usual.push_str(&script[..1].to_ascii_uppercase());
        usual.push_str(&script[1..].to_ascii_lowercase());
    }

    let region = |subtag: &&str| match subtag.len() {
        2 => alphabetic(subtag),
        3 => subtag.bytes().all(|byte| byte.is_ascii_digit()),
        _ => false,
    };

    if let Some(region) = subtags.next_if(region) {
        usual.push('-');
        usual.push_str(&region.to_ascii_uppercase());
    }

    let mut variants = Vec::new();
    for variant in subtags {
        let alphanumeric = variant.bytes().all(|byte| byte.is_ascii_alphanumeric());
        let shaped = match variant.len() {
            4 => variant.starts_with(|c: char| c.is_ascii_digit()),
            5..=8 => true,
            _ => false,
        };

        if !alphanumeric || !shaped {
            return None;
        }

        variants.push(variant.to_ascii_lowercase());
    }

    variants.sort_unstable();
    if variants.windows(2).any(|pair| pair[0] == pair[1]) {
        return None;
    }

    for variant in variants {
        usual.push('-');
        usual.push_str(&variant);
    }

    Some(usual)
}

#[cfg(test)]
mod tests;
