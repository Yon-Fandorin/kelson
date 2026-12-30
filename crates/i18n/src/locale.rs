//! Reads requested language tags and POSIX locale names.

use crate::{extensions::parse_with_extensions, tag::Tag};

// Parses a requested tag or a POSIX locale such as `sr_RS.UTF-8@latin`. The codeset is left
// out, and a modifier that names a script gives it to a tag that writes none.
pub fn parse(locale: &str) -> Option<Tag> {
    let (name, modifier) = locale.split_once('@').unwrap_or((locale, ""));
    let tag = name.split('.').next().unwrap_or_default().trim();
    let parsed = parse_with_extensions(tag)?;

    // These modifiers in the glibc list of locales name a script.
    Some(match modifier.trim() {
        "cyrillic" => parsed.or_script("Cyrl"),
        "devanagari" => parsed.or_script("Deva"),
        "latin" => parsed.or_script("Latn"),
        _ => parsed,
    })
}
