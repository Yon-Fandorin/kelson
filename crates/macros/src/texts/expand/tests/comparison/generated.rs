//! Packages written at random from a seed that does not change, so that each run compares the same
//! ones. `texts!` refuses some of what comes out, which is left out.

use std::fmt::Write as _;

use kelson_i18n::Value;

use super::{
    both::Both,
    random::Random,
    samples::{CHOOSING, INTEGERS, samples},
    writer::{IN_SELECTOR, Writer},
};
use crate::texts::plural;

const PACKAGES: usize = 2_000;

// How many sets of values each package is compared with.
const ROUNDS: usize = 12;

const LANGUAGES: [&str; 12] = [
    "en", "ko", "ar", "lt", "ru", "cy", "lv", "pt", "pt-PT", "he", "fil", "gd",
];

#[test]
fn packages_written_at_random_show_what_fluent_shows() {
    let samples = samples();
    let mut random = Random::new(0x9e37_79b9_7f4a_7c15);
    let (mut accepted, mut compared) = (0, 0);
    for _ in 0..PACKAGES {
        let tag = *random.pick(&LANGUAGES);
        let [app, errors] = Writer::new(&mut random, tag).package();
        let files = [&app, &errors].map(|file| file.replace(IN_SELECTOR, "true"));
        let for_fluent = [&app, &errors].map(|file| file.replace(IN_SELECTOR, "false"));
        let Ok(both) = Both::against(
            tag,
            [&files[0], &files[1]],
            [&for_fluent[0], &for_fluent[1]],
        ) else {
            continue;
        };

        accepted += 1;

        for _ in 0..ROUNDS {
            let values = ["n", "m", "s", "g", "v"].map(|name| {
                // Favor numbers for counts and names for string selectors.
                let sample = match name {
                    "n" | "m" if random.chance(80) => Value::Integer(*random.pick(&INTEGERS)),
                    "s" | "g" if random.chance(60) => Value::Text((*random.pick(&CHOOSING)).into()),
                    _ => random.pick(&samples).clone(),
                };

                (name, sample)
            });

            compared += both.assert_same(&values);
        }
    }

    // Too few would compare little.
    assert!(accepted > PACKAGES / 4, "{accepted} of {PACKAGES} accepted");
    assert!(compared > PACKAGES * ROUNDS, "{compared} compared");
}

// Numbers that Fluent and CLDR 48 both put in `other`, or both do not, in every language of
// `LANGUAGES`. With other numbers, the two may differ where `[other]` stands beside a name.
const AGREED: [i64; 11] = [0, 1, 2, 3, 5, 11, 21, 101, 1001, -1, -5];

// The numbers that a select of `select_in_any_order` writes, as keys and as what chooses.
const KEYS: [&str; 4] = ["0", "1", "2", "5"];

// Which branch a number takes depends on the order of the keys and on the place of the default. The
// packages above keep `[other]` last beside a name, and these put it anywhere.
#[test]
fn selects_in_any_order_show_what_fluent_shows() {
    let mut random = Random::new(0x2545_f491_4f6c_dd1d);
    let numbers = AGREED.map(Value::Integer);
    let names = ["x", "other", "one"].map(|name| Value::Text(name.into()));
    let (mut accepted, mut compared) = (0, 0);
    for _ in 0..PACKAGES {
        let tag = *random.pick(&LANGUAGES);
        let [app, errors] = package_of_one_select(&mut random, tag);
        let Ok(both) = Both::new(tag, &app, &errors) else {
            continue;
        };

        accepted += 1;

        for value in numbers.iter().chain(&names) {
            compared += both.assert_same(&[("n", value.clone())]);
        }
    }

    assert!(accepted > PACKAGES / 4, "{accepted} of {PACKAGES} accepted");
    assert!(
        compared > PACKAGES * AGREED.len() / 4,
        "{compared} compared"
    );
}

// Returns `app.ftl` and `errors.ftl` with one select, which a value chooses or the files decide.
fn package_of_one_select(random: &mut Random, tag: &str) -> [String; 2] {
    match random.below(4) {
        0 => {
            let select = select_in_any_order(random, tag, "$n");

            [String::new(), format!("e = {select}\n")]
        },
        // The caller passes its number to a term.
        1 => {
            let select = select_in_any_order(random, tag, "$k");
            let app = format!("-t = {select}\nm = {{ -t(k: NUMBER($n)) }}\n");

            [app, "e = { m }\n".to_owned()]
        },
        2 => {
            let select = select_in_any_order(random, tag, "$k");
            let number = random.pick(&KEYS);
            let app = format!("-t = {select}\nm = {{ -t(k: {number}) }}\n");

            [app, String::new()]
        },
        _ => {
            let number = *random.pick(&KEYS);
            let select = select_in_any_order(random, tag, number);

            [format!("m = {select}\n"), String::new()]
        },
    }
}

// Returns a select on `selector` with numbers and names as keys, in any order and with any of
// them as the default. Each branch shows a letter of its own.
fn select_in_any_order(random: &mut Random, tag: &str, selector: &str) -> String {
    let mut keys: Vec<&str> = KEYS.into_iter().filter(|_| random.chance(30)).collect();
    // Beside a name, `other` is the only category that a select may list.
    if random.chance(50) {
        keys.push("x");
    } else {
        keys.extend(
            ["zero", "one", "two", "few", "many"]
                .into_iter()
                .filter(|category| plural::check_category(tag, category).is_ok())
                .filter(|_| random.chance(30)),
        );
    }

    if keys.is_empty() || random.chance(70) {
        keys.push("other");
    }

    for last in (1..keys.len()).rev() {
        keys.swap(last, random.below(last + 1));
    }

    let default = random.below(keys.len());

    let mut select = format!("{{ {selector} ->\n");
    for (index, (key, letter)) in keys.iter().zip('A'..).enumerate() {
        let star = if index == default { "*" } else { " " };
        let _ = writeln!(select, "   {star}[{key}] {letter}");
    }

    select.push_str(" }");

    select
}
