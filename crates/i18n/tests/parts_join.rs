//! Checks that joining the parts of each translation reproduces the rendered text.

#![cfg(feature = "texts")]

use kelson_i18n::{Languages, Localize, Part};

mod text {
    kelson_i18n::texts!("tests/parts", ["en"], partial = ["ko"]);
}

// The texts of the other tests and of the documentation, which are joined again too.
mod locales {
    kelson_i18n::texts!("tests/locales", ["en", "ko"]);
}

mod partial {
    kelson_i18n::texts!("tests/partial", ["en", "ko"], partial = ["en-GB"]);
}

mod documentation {
    kelson_i18n::texts!("locales", ["en", "ko"]);
}

use text::Text;

// Asserts that the parts of every text join into the text, in every language of `languages`.
fn assert_joins<T: Localize>(languages: Languages, texts: &[T]) {
    for language in languages.iter() {
        for text in texts {
            let parts = language.parts(text);
            let joined: String = parts
                .iter()
                .map(|part| match part {
                    Part::Literal(text) => text.as_ref(),
                    Part::Value { text, .. } => text.as_str(),
                })
                .collect();

            assert_eq!(joined, language.text(text), "{language}");
            assert!(
                !parts
                    .windows(2)
                    .any(|pair| matches!(pair, [Part::Literal(_), Part::Literal(_)])),
                "{language}: {parts:?}"
            );
            assert!(
                !parts.contains(&Part::Literal("".into())),
                "{language}: {parts:?}"
            );
        }
    }
}

#[test]
fn the_parts_of_every_test_text_join_into_the_text() {
    for n in [-1_234_567, 0, 1, 2, 1000] {
        for held in ["", "Ann", "admin"] {
            let owned = || held.to_owned();
            assert_joins(
                text::languages(),
                &[
                    Text::Badge { n },
                    Text::Beside {
                        first: owned(),
                        second: owned(),
                    },
                    Text::Choice {
                        count: n,
                        total: owned(),
                    },
                    Text::Control { n },
                    Text::Echo { name: owned() },
                    Text::Fixed,
                    Text::FixedBadge { total: owned() },
                    Text::Grouped { amount: n },
                    Text::Hollow {
                        first: owned(),
                        flag: owned(),
                        second: owned(),
                    },
                    Text::Joined { n },
                    Text::Mixed { amount: n },
                    Text::Names {
                        user_name: owned(),
                        r#type: owned(),
                    },
                    Text::OnlyChooses { count: n },
                    Text::Order {
                        user: owned(),
                        file: owned(),
                    },
                    Text::Plain { amount: n },
                    Text::RawAmount { amount: owned() },
                    Text::Subject { name: owned() },
                    Text::Title { name: owned() },
                    Text::Twice { name: owned() },
                    Text::Wrapped { amount: n },
                ],
            );
            assert_joins(
                locales::languages(),
                &[
                    locales::Text::Greeting {
                        name: owned(),
                        id: owned(),
                    },
                    locales::Text::Keyword {
                        r#type: owned(),
                        r#gen: owned(),
                    },
                    locales::Text::Rank { place: n },
                    locales::Text::Role { role: owned() },
                    locales::Text::Serial { serial: owned() },
                    locales::Text::Signature { name: owned() },
                    locales::Text::StatusPaid,
                    locales::Text::StatusShipped,
                    locales::Text::TasksLeft { count: n },
                    locales::Text::Total { amount: n },
                    locales::Text::Welcome,
                    locales::Text::WelcomeBack { name: owned() },
                ],
            );
            assert_joins(
                partial::languages(),
                &[
                    partial::Text::Color,
                    partial::Text::Label { count: n },
                    partial::Text::Size,
                ],
            );
            assert_joins(
                documentation::languages(),
                &[
                    documentation::Text::Greeting {
                        name: owned(),
                        id: owned(),
                    },
                    documentation::Text::StatusPaid,
                    documentation::Text::StatusShipped,
                    documentation::Text::TasksLeft { count: n },
                ],
            );
        }
    }
}
