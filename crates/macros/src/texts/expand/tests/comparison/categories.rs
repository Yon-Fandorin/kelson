//! The categories that `texts!` lets a file choose by are those that Fluent chooses alike, in every
//! language of CLDR. A release of either that changes that fails here.

use kelson_i18n::Value;

use super::reference::Reference;
use crate::texts::{cldr::Rule, plural};

const DATA: &str = include_str!("../../../../../cldr/plurals.json");

// A message that shows which category its number takes.
const MESSAGE: &str = "c = { $n ->\n    [zero] zero\n    [one] one\n    [two] two\n    \
                       [few] few\n    [many] many\n   *[other] other\n }\n";

// Returns the languages of the data, and the codes that CLDR has replaced, which a file may name.
fn languages() -> Vec<&'static str> {
    let (_, cardinal) = DATA.split_once("\"plurals-type-cardinal\"").unwrap();

    cardinal
        .lines()
        .filter_map(|line| line.trim().strip_suffix("\": {"))
        .map(|opened| opened.trim_start_matches('"'))
        .chain(["in", "iw", "ji"])
        .collect()
}

// Returns whole numbers, and numbers with a fraction.
fn numbers() -> (Vec<i64>, Vec<f64>) {
    let large = [
        1_000, 1_001, 100_000, 1_000_000, 1_000_001, 1_100_000, 2_000_000,
    ];
    let integers = (0..=200)
        .chain(large)
        .chain([-1, -2, -5, -11, -21, -1_000_000])
        .collect();
    let fractions = (0..=250)
        .map(|hundredths| f64::from(hundredths) / 100.0)
        .filter(|number| number.fract() != 0.0)
        .chain([10.5, 11.5, 21.1, 100.01, 1_000_000.5, -1.5])
        .collect();

    (integers, fractions)
}

#[test]
fn an_accepted_category_takes_the_numbers_that_it_takes_in_fluent() {
    let (integers, fractions) = numbers();
    let mut compared = 0;
    for tag in languages() {
        let accepted: Vec<&str> = ["zero", "one", "two", "few", "many"]
            .into_iter()
            .filter(|category| plural::check_category(tag, category).is_ok())
            .collect();
        if accepted.is_empty() {
            continue;
        }

        let decimals = plural::decimals_follow_cldr(tag);
        let fluent = Reference::new(tag, &[MESSAGE], decimals);
        let rule = Rule::of(tag).unwrap_or_else(|| panic!("no rule for {tag}"));
        let whole = integers
            .iter()
            .map(|&number| (number.to_string(), Value::Integer(number)));
        // Where Fluent differs on fractions, the program passes them as text, which takes no
        // category.
        let fractional = fractions
            .iter()
            .filter(|_| decimals)
            .map(|&number| (number.to_string(), Value::Float(number)));
        for (written, number) in whole.chain(fractional) {
            let chosen = fluent.message("c", None, &[("n", number)]).unwrap();
            let category = rule.category(&written);
            for &one in &accepted {
                assert_eq!(category == one, chosen == one, "{tag} {written} `[{one}]`");
            }

            // `[other]` may be a branch of its own only where every category is alike.
            if plural::check_other_position(tag).is_ok() {
                assert_eq!(category == "other", chosen == "other", "{tag} {written}");
            }

            compared += 1;
        }
    }

    assert!(compared > 50_000, "{compared}");
}
