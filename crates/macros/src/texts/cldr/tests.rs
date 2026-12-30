//! The rules of every language against the numbers that CLDR lists beside each.

use super::{Rule, read::DATA};

// Returns each language of the data with the numbers that it lists for each category.
fn listed() -> Vec<(&'static str, &'static str, Vec<String>)> {
    let (_, cardinal) = DATA.split_once("\"plurals-type-cardinal\"").unwrap();
    let mut language = "";
    let mut listed = Vec::new();
    for line in cardinal.lines().map(str::trim) {
        if let Some(opened) = line.strip_suffix("\": {") {
            language = opened.trim_start_matches('"');
        }

        let Some(rule) = line.strip_prefix("\"pluralRule-count-") else {
            continue;
        };

        let (category, rule) = rule.split_once("\": \"").unwrap();
        // The condition stands before the first `@`, and the numbers of the category after it.
        let samples = rule.find('@').map_or("", |at| &rule[at..]);
        let numbers = samples
            .split([',', ' ', '"'])
            .filter(|word| word.starts_with(|c: char| c.is_ascii_digit()))
            // Compact numbers, such as `1c6`, are left out, since no file writes one.
            .filter(|word| !word.contains(['c', 'e']))
            .flat_map(expand)
            .collect();
        listed.push((language, category, numbers));
    }

    listed
}

// Returns the numbers of a sample: itself, or each of a range such as `0.0~0.3`.
fn expand(sample: &str) -> Vec<String> {
    let (first, last) = sample.split_once('~').unwrap_or((sample, sample));
    let decimals = first
        .split_once('.')
        .map_or(0, |(_, decimals)| decimals.len());
    let units = |number: &str| number.replace('.', "").parse::<u64>().unwrap();
    let scale = 10_u64.pow(u32::try_from(decimals).unwrap());

    (units(first)..=units(last))
        .map(|unit| match decimals {
            0 => unit.to_string(),
            _ => format!("{}.{:0decimals$}", unit / scale, unit % scale),
        })
        .collect()
}

#[test]
fn every_language_chooses_the_categories_of_its_samples() {
    let listed = listed();
    let mut compared = 0;
    for (language, category, numbers) in &listed {
        let rule = Rule::of(language).unwrap_or_else(|| panic!("no rule for {language}"));
        for number in numbers {
            assert_eq!(rule.category(number), *category, "{language} {number}");
            compared += 1;
        }
    }

    // Check both totals against the CLDR release to catch a partially read file.
    let mut languages: Vec<&str> = listed.iter().map(|&(language, ..)| language).collect();
    languages.dedup();
    assert_eq!((languages.len(), compared), (224, 12_180));
}

#[test]
fn a_tag_takes_the_rule_of_its_language() {
    let category = |tag: &str, number: &str| Rule::of(tag).map(|rule| rule.category(number));

    assert_eq!(category("en-GB", "1"), Some("one"));
    // Only `pt-PT` itself has rules of its own.
    assert_eq!(category("pt-PT", "0"), Some("other"));
    assert_eq!(category("pt-Latn-PT", "0"), Some("one"));
    assert_eq!(category("pt-BR", "0"), Some("one"));
    // CLDR has replaced these codes.
    for (old, new) in [("in", "id"), ("iw", "he"), ("ji", "yi")] {
        for number in ["0", "1", "2", "1.5"] {
            assert_eq!(
                category(old, number),
                category(new, number),
                "{old} {number}"
            );
        }
    }

    assert_eq!(category("qaa", "1"), None);
}

#[test]
fn a_negative_number_chooses_as_its_digits() {
    let rule = Rule::of("en").unwrap();

    assert_eq!(rule.category("-1"), "one");
    assert_eq!(rule.category("-1.0"), "other");
}
