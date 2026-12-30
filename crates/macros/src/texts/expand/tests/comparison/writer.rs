//! Writes Fluent files for the comparison tests from a seeded sequence.

use std::fmt::Write as _;

use super::random::Random;
use crate::texts::plural;

// Stands for the value of `useGrouping` in a selector: `true` for `texts!`, which chooses by the
// plain number, and `false` for Fluent.
pub const IN_SELECTOR: &str = "§";

// Where a pattern is written, which decides what it may refer to.
#[derive(Clone, Copy)]
enum Place {
    // The message at this index of `app.ftl`.
    Text(usize),
    // The message at this index of `errors.ftl`.
    Error(usize),
    // The term without arguments.
    Plain,
    // The term that reads `$count` and `$case`.
    Cased,
}

pub struct Writer<'r> {
    random: &'r mut Random,
    tag: &'static str,
}

impl<'r> Writer<'r> {
    pub fn new(random: &'r mut Random, tag: &'static str) -> Self {
        Self { random, tag }
    }

    // Returns `app.ftl` and `errors.ftl`.
    pub fn package(&mut self) -> [String; 2] {
        let gender = *self.random.pick(&["neuter", "masculine", "{ \"neuter\" }"]);
        let mut app = format!(
            "-plain = {}\n    .gender = {gender}\n-cased = {}\n",
            self.pattern(Place::Plain, 1),
            self.pattern(Place::Cased, 2),
        );
        for index in 0..3 {
            let _ = writeln!(app, "m{index} = {}", self.pattern(Place::Text(index), 2));
        }

        let mut errors = String::new();
        for index in 0..2 {
            let _ = writeln!(
                errors,
                "e{index} = {}",
                self.pattern(Place::Error(index), 2)
            );
            if self.random.chance(30) {
                let _ = writeln!(
                    errors,
                    "    .help = {}",
                    self.pattern(Place::Error(index), 1)
                );
            }
        }

        [app, errors]
    }

    fn pattern(&mut self, place: Place, depth: usize) -> String {
        let mut pattern = String::new();
        for _ in 0..=self.random.below(2) {
            pattern.push_str(&self.element(place, depth));
        }

        // A pattern of spaces alone is none.
        if pattern.trim().is_empty() {
            pattern.push_str("{ \"\" }");
        }

        pattern
    }

    fn element(&mut self, place: Place, depth: usize) -> String {
        match self.random.below(if depth == 0 { 7 } else { 10 }) {
            0 => (*self.random.pick(&[
                "Hi",
                " and ",
                " ",
                "é",
                "한글",
                "x.y",
                "[1] *",
                "\u{1}",
                "\u{4}\u{5}a",
                "\u{6}\u{7}\u{8}",
                "\t",
                "\n      more",
            ]))
            .to_owned(),
            1 => format!(
                "{{ {} }}",
                self.random.pick(&[
                    r#""{""#,
                    r#""}""#,
                    r#""\\""#,
                    r#""\"""#,
                    r#""\u0000""#,
                    r#""\u0007\u0008""#,
                    r#""\U01F600""#,
                    r#""""#,
                    r#""  ""#,
                    "0",
                    "5",
                    "-1234567",
                    "1.50",
                    "-0",
                ])
            ),
            // The term without arguments has no value to show.
            2 | 3 if matches!(place, Place::Plain) => "plain".to_owned(),
            2 => format!("{{ ${} }}", self.variable(place)),
            3 => {
                let number = self.number_variable(place);
                let option = self.option();

                format!("{{ NUMBER(${number}{option}) }}")
            },
            4 => {
                let value = *self.random.pick(&[
                    "1234567",
                    "-1234.5",
                    "12",
                    "\"+1234567\"",
                    "\"1234.5\"",
                    "{ 1234567 }",
                ]);
                let option = self.option();

                format!("{{ NUMBER({value}{option}) }}")
            },
            5 => self.message_reference(place),
            6 => self.term_reference(place),
            _ => self.select(place, depth - 1),
        }
    }

    // Returns whether kelson knows that the language groups digits with commas, without which
    // `useGrouping` may not be `true`.
    fn groups(&self) -> bool {
        matches!(self.tag, "en" | "ko" | "cy" | "fil")
    }

    fn option(&mut self) -> &'static str {
        match self.random.below(3) {
            0 if self.groups() => ", useGrouping: \"true\"",
            1 => ", useGrouping: \"false\"",
            _ => "",
        }
    }

    fn number_variable(&mut self, place: Place) -> &'static str {
        match place {
            Place::Cased => "count",
            _ => self.random.pick(&["n", "m"]),
        }
    }

    fn name_variable(&mut self, place: Place) -> &'static str {
        match place {
            Place::Cased => "case",
            _ => self.random.pick(&["s", "g"]),
        }
    }

    fn variable(&mut self, place: Place) -> &'static str {
        match place {
            Place::Cased => self.random.pick(&["count", "case"]),
            _ => self.random.pick(&["n", "m", "s", "g", "v"]),
        }
    }

    fn message_reference(&mut self, place: Place) -> String {
        match place {
            Place::Text(index) if index > 0 => format!("{{ m{} }}", self.random.below(index)),
            Place::Error(index) if index > 0 && self.random.chance(30) => "{ e0 }".to_owned(),
            Place::Error(_) => format!("{{ m{} }}", self.random.below(3)),
            _ => "ref".to_owned(),
        }
    }

    fn term_reference(&mut self, place: Place) -> String {
        if matches!(place, Place::Plain | Place::Cased) {
            return "term".to_owned();
        }

        if self.random.chance(30) {
            return "{ -plain }".to_owned();
        }

        let case = *self.random.pick(&["male", "female", "x", "other"]);
        let count = match self.random.below(3) {
            0 => (*self.random.pick(&["0", "1", "2", "5", "11", "1000"])).to_owned(),
            _ => format!("NUMBER(${})", self.number_variable(place)),
        };

        format!("{{ -cased(case: \"{case}\", count: {count}) }}")
    }

    fn select(&mut self, place: Place, depth: usize) -> String {
        let attribute = !matches!(place, Place::Plain | Place::Cased);

        match self.random.below(if attribute { 7 } else { 6 }) {
            0..=2 if !matches!(place, Place::Plain) => {
                let variable = self.number_variable(place);
                let selector = match self.random.below(4) {
                    0 => format!("NUMBER(${variable})"),
                    1 if self.groups() => {
                        format!("NUMBER(${variable}, useGrouping: \"{IN_SELECTOR}\")")
                    },
                    _ => format!("${variable}"),
                };

                self.number_select(&selector, place, depth)
            },
            3 if !matches!(place, Place::Plain) => {
                let selector = format!("${}", self.name_variable(place));

                self.name_select(&selector, &["male", "female", "x"], place, depth)
            },
            6 => self.name_select("-plain.gender", &["neuter", "masculine"], place, depth),
            4 => {
                let selector = *self.random.pick(&["0", "1", "2", "3", "11", "1000000"]);

                self.number_select(selector, place, depth)
            },
            _ => {
                let selector = *self.random.pick(&["\"male\"", "\"x\"", "\"one\""]);

                self.name_select(selector, &["male", "female", "x"], place, depth)
            },
        }
    }

    fn number_select(&mut self, selector: &str, place: Place, depth: usize) -> String {
        let decimals = matches!(place, Place::Error(_)) && plural::decimals_follow_cldr(self.tag);
        let mut keys: Vec<&str> = ["0", "1", "2", "5", "1000"]
            .into_iter()
            .filter(|_| self.random.chance(20))
            .collect();
        if decimals && self.random.chance(15) {
            keys.push("1.5");
        }

        keys.extend(
            ["zero", "one", "two", "few", "many"]
                .into_iter()
                .filter(|category| plural::check_category(self.tag, category).is_ok())
                .filter(|_| self.random.chance(40)),
        );

        // Where `[other]` need not be last, another branch is the default now and then. A term
        // keeps it, so that a call may pass any number.
        let any = plural::check_other_position(self.tag).is_ok() && !matches!(place, Place::Cased);
        let default = if !keys.is_empty() && any && self.random.chance(30) {
            self.random.below(keys.len())
        } else {
            keys.push("other");

            keys.len() - 1
        };

        self.branches(selector, &keys, default, place, depth)
    }

    fn name_select(
        &mut self,
        selector: &str,
        names: &[&'static str],
        place: Place,
        depth: usize,
    ) -> String {
        let mut keys: Vec<&str> = names
            .iter()
            .copied()
            .filter(|_| self.random.chance(60))
            .collect();
        // `[other]` beside names stays last, where Fluent and CLDR 48 cannot differ over it. A
        // term keeps it, so that a call may pass any name.
        let default =
            if !keys.is_empty() && !matches!(place, Place::Cased) && self.random.chance(50) {
                self.random.below(keys.len())
            } else {
                keys.push("other");

                keys.len() - 1
            };

        self.branches(selector, &keys, default, place, depth)
    }

    fn branches(
        &mut self,
        selector: &str,
        keys: &[&str],
        default: usize,
        place: Place,
        depth: usize,
    ) -> String {
        let mut select = format!("{{ {selector} ->\n");
        for (index, key) in keys.iter().enumerate() {
            let star = if index == default { "*" } else { " " };
            let _ = writeln!(select, "   {star}[{key}] {}", self.pattern(place, depth));
        }

        select.push_str(" }");

        select
    }
}
