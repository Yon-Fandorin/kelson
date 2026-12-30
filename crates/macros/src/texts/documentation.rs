//! Builds rustdoc for each generated variant from its translations.

use super::translation::Translation;

// Returns what the editor shows for a variant: its key, where it is and each translation.
pub fn doc(key: &str, translations: &[Translation<'_>]) -> String {
    let mut doc = String::new();
    for translation in translations {
        let Some(message) = translation.messages.get(key) else {
            continue;
        };

        if doc.is_empty() {
            let place = translation.place(message.id);
            doc = format!("`{key}` in `{place}`.");
        }

        let source = visible(&translation.source(message.id));
        // The fence is longer than any run of backticks in the translation.
        let run = source.split(|c| c != '`').map(str::len).max();
        let fence = "`".repeat(run.unwrap_or(0).max(2) + 1);
        doc.push_str(&format!(
            "\n\n`{}`:\n\n{fence}ftl\n{source}\n{fence}",
            translation.tag
        ));
    }

    doc
}

// Writes out the characters that reorder the text around them, which rustc refuses in source.
fn visible(source: &str) -> String {
    source
        .chars()
        .map(|c| match c {
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => c.escape_unicode().to_string(),
            _ => c.to_string(),
        })
        .collect()
}
