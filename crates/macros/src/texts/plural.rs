//! The plural categories that a language may choose by. `texts!` chooses them by the rules of
//! CLDR, and keeps to those that Fluent chooses alike, so that a file reads the same in both.
//! Fluent uses the rules of `intl_pluralrules` 7.0.2, which differ from CLDR in some languages.
//!
//! The tables show where `fluent-bundle` 0.16.0 and Node 24.16.0's `Intl.PluralRules` (CLDR 48)
//! agree on plural categories for integer and fractional samples. Tags with
//! a script, region or variant choose as their language does, except those of Portuguese in
//! Portugal.

// Languages that choose every category as CLDR 48 does.
const MATCHING: &[&str] = &[
    "af", "ak", "am", "an", "as", "asa", "ast", "az", "bem", "bez", "bg", "bho", "bm", "bn", "bo",
    "brx", "bs", "ce", "ceb", "cgg", "chr", "ckb", "cs", "cy", "da", "de", "dsb", "dv", "dz", "ee",
    "el", "en", "eo", "et", "eu", "fa", "ff", "fi", "fil", "fo", "fur", "fy", "ga", "gd", "gl",
    "gsw", "gu", "guw", "gv", "ha", "haw", "hi", "hr", "hsb", "hu", "hy", "ia", "id", "ig", "ii",
    "in", "io", "is", "iu", "ja", "jbo", "jgo", "ji", "jmc", "jv", "jw", "ka", "kab", "kaj", "kcg",
    "kde", "kea", "kk", "kkj", "kl", "km", "kn", "ko", "ks", "ksb", "ksh", "ku", "ky", "lag", "lb",
    "lg", "lkt", "ln", "lo", "mas", "mg", "mgo", "mk", "ml", "mn", "mr", "ms", "my", "nah", "naq",
    "nb", "nd", "ne", "nl", "nn", "nnh", "no", "nqo", "nr", "nso", "ny", "nyn", "om", "or", "os",
    "osa", "pa", "pap", "pcm", "pl", "ps", "rm", "rof", "ru", "rwk", "sah", "saq", "sat", "sc",
    "sd", "sdh", "se", "seh", "ses", "sg", "sh", "shi", "si", "sk", "sl", "sma", "smi", "smj",
    "smn", "sms", "sn", "so", "sq", "sr", "ss", "ssy", "st", "su", "sv", "sw", "syr", "ta", "te",
    "teo", "th", "ti", "tig", "tk", "tl", "tn", "to", "tr", "ts", "tzm", "ug", "uk", "ur", "uz",
    "ve", "vi", "vo", "vun", "wa", "wae", "wo", "xh", "xog", "yi", "yo", "yue", "zh", "zu",
];

// Languages that choose some categories otherwise, and those categories. The others match.
const DIFFERING: &[(&str, &[&str])] = &[
    ("ar", &["few", "many"]),
    ("ars", &["few", "many"]),
    ("be", &["few", "many"]),
    ("br", &["few"]),
    ("ca", &["many"]),
    ("es", &["many"]),
    ("fr", &["many"]),
    ("he", &["many"]),
    ("it", &["many"]),
    ("iw", &["many"]),
    ("kw", &["two"]),
    ("lt", &["one", "few"]),
    ("lv", &["zero"]),
    ("mo", &["few"]),
    ("mt", &["two", "few", "many"]),
    ("prg", &["zero"]),
    ("pt", &["many"]),
    ("ro", &["few"]),
    ("scn", &["many"]),
];

// Languages in which a number with a fraction takes another branch than in CLDR 48, also among
// the categories that are not refused. The others follow CLDR for them.
const DIFFERING_DECIMALS: &[&str] = &["be", "br", "he", "is", "iw", "kw", "lt", "lv", "prg"];

// Languages that have the category `zero` in CLDR 48.
const WITH_ZERO: &[&str] = &["ar", "ars", "cy", "ksh", "kw", "lag", "lv", "prg"];

// Returns why a file of the language `tag` cannot choose by the plural category `category`.
pub fn check_category(tag: &str, category: &str) -> Result<(), String> {
    const INSTEAD: &str = "choose by numbers, such as `[1]`, and `*[other]`";

    let Some(differing) = differing(tag) else {
        return Err(format!(
            "kelson has not checked the plural rules of `{tag}`; {INSTEAD}"
        ));
    };

    if differing.contains(&category) {
        return Err(format!(
            "{INSTEAD} in place of `[{category}]`, which Fluent chooses otherwise than CLDR in \
             `{tag}`"
        ));
    }

    // Translation tools keep the other categories of the source, so only `zero` is refused.
    if category == "zero" && !WITH_ZERO.contains(&language(tag)) {
        return Err(format!(
            "`{tag}` has no plural category `zero`, so `[zero]` never matches; write `[0]`"
        ));
    }

    Ok(())
}

// Returns whether Fluent chooses the plural category of a number with a fraction in `tag` as
// CLDR 48 does. Where it does not, such a number is passed as text.
pub fn decimals_follow_cldr(tag: &str) -> bool {
    !DIFFERING_DECIMALS.contains(&language(tag))
}

// Returns why `[other]` must be the default and the last branch in `tag`, if it must. A number
// that the library alone puts in `other` then gets the same text as in CLDR.
pub fn check_other_position(tag: &str) -> Result<(), String> {
    const INSTEAD: &str = "make `[other]` the default and the last branch, `*[other]`";

    match differing(tag) {
        Some([]) => Ok(()),
        Some(_) => Err(format!(
            "{INSTEAD}: Fluent's plural rules for `{tag}` differ from CLDR's"
        )),
        None => Err(format!(
            "kelson has not checked the plural rules of `{tag}`, so {INSTEAD}"
        )),
    }
}

// Returns the categories that `tag` chooses otherwise than CLDR 48, or `None` if it was not
// compared.
fn differing(tag: &str) -> Option<&'static [&'static str]> {
    // The library has rules of its own for `pt-PT`, which differ from CLDR as those of `pt` do,
    // and none for its variants.
    if tag.starts_with("pt-PT-") {
        return None;
    }

    let language = language(tag);
    let differing = DIFFERING.iter().find(|(one, _)| *one == language);
    if let Some(&(_, categories)) = differing {
        return Some(categories);
    }

    MATCHING.contains(&language).then_some(&[])
}

fn language(tag: &str) -> &str {
    tag.split('-').next().unwrap_or(tag)
}

#[cfg(test)]
mod tests;
