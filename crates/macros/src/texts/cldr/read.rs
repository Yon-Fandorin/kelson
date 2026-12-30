//! Reads the rule of a language from the data of CLDR.

use super::rule::{Condition, Operand, Relation, Rule};

// The data of `cldr-core` as released, which `cldr/README.md` describes.
pub const DATA: &str = include_str!("../../../cldr/plurals.json");

impl Rule {
    // Returns the rule of the language `tag`, or `None` if CLDR has none for it.
    pub fn of(tag: &str) -> Option<Self> {
        let language = tag.split('-').next().unwrap_or(tag);
        // CLDR has replaced these codes and no longer lists them.
        let language = match language {
            "in" => "id",
            "iw" => "he",
            "ji" => "yi",
            _ => language,
        };

        // A few rules are for a tag with a region or script, such as `pt-PT`.
        let written = written_rules(tag).or_else(|| written_rules(language))?;

        let mut categories = Vec::new();
        for (category, text) in written {
            let condition = read_condition(text)?;
            if !condition.is_empty() {
                categories.push((category, condition));
            }
        }

        Some(Self::new(categories))
    }
}

// Returns the conditions of the categories of `language` but `other`, as the data writes them
// without their samples, or `None` if it does not list the language.
fn written_rules(language: &str) -> Option<Vec<(&'static str, &'static str)>> {
    let (_, cardinal) = DATA.split_once("\"plurals-type-cardinal\"")?;
    let mut lines = cardinal.lines().map(str::trim);
    let opening = format!("\"{language}\": {{");
    lines.find(|line| *line == opening)?;

    let rules = lines
        .take_while(|line| !line.starts_with('}'))
        .filter_map(|line| {
            line.strip_prefix("\"pluralRule-count-")?
                .split_once("\": \"")
        })
        .filter(|&(category, _)| category != "other")
        .map(|(category, rule)| {
            let condition = rule.split(['@', '"']).next().unwrap_or_default();

            (category, condition.trim())
        })
        .collect();

    Some(rules)
}

// Parses a condition such as `v = 0 and i % 10 = 2..4 or v != 0`, or returns `None` if it has a
// form that no rule of CLDR 48 has.
fn read_condition(text: &str) -> Option<Condition> {
    let mut groups = Vec::new();
    for group in text.split(" or ") {
        let mut relations = Vec::new();
        let mut possible = true;
        for relation in group.split(" and ") {
            let (left, negated, right) = match relation.split_once(" != ") {
                Some((left, right)) => (left, true, right),
                None => {
                    let (left, right) = relation.split_once(" = ")?;

                    (left, false, right)
                },
            };

            let (operand, modulus) = match left.split_once(" % ") {
                Some((operand, modulus)) => (operand, Some(modulus.parse().ok()?)),
                None => (left, None),
            };

            let ranges = right
                .split(',')
                .map(|range| {
                    let (first, last) = range.split_once("..").unwrap_or((range, range));

                    Some((first.parse().ok()?, last.parse().ok()?))
                })
                .collect::<Option<Vec<(u64, u64)>>>()?;
            let operand = match operand {
                "n" => Operand::N,
                "i" => Operand::I,
                "v" => Operand::V,
                "f" => Operand::F,
                "t" => Operand::T,
                // No number here is compact, so the exponent is zero.
                "c" | "e" => {
                    possible &= ranges.iter().any(|&(first, _)| first == 0) != negated;
                    continue;
                },
                _ => return None,
            };

            relations.push(Relation {
                operand,
                modulus,
                negated,
                ranges,
            });
        }

        if possible {
            groups.push(relations);
        }
    }

    Some(groups)
}
