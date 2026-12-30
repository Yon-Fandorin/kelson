//! Renders the texts that `texts!` generates.

#![cfg(feature = "texts")]

use std::borrow::Cow;

use kelson_i18n::{Languages, Localize};

mod text {
    kelson_i18n::texts!("tests/locales", ["en", "ko"]);
}

use text::Text;

fn render(tag: &str, value: impl Localize) -> String {
    text::languages().for_tag(tag).text(value).into_owned()
}

#[test]
fn renders_each_language() {
    let tasks = |tag, count| render(tag, Text::TasksLeft { count });

    assert_eq!(tasks("en", 1), "One task left.");
    assert_eq!(tasks("en", 3), "3 tasks left.");
    assert_eq!(tasks("en", -1), "One task left.");
    assert_eq!(tasks("ko", 1), "할 일이 1개 남았습니다.");
    assert_eq!(render("ko", Text::StatusPaid), "결제 완료");
}

// A text of words alone is the program's own, also where a term gives some of them.
#[test]
fn a_text_of_words_alone_is_not_copied() {
    let english = text::languages().default_language();

    assert!(matches!(
        english.text(Text::StatusPaid),
        Cow::Borrowed("Paid")
    ));
    assert!(matches!(
        english.text(Text::Welcome),
        Cow::Borrowed("Welcome to Kelson.")
    ));
}

#[test]
fn renders_values_terms_and_referenced_messages() {
    let greeting = Text::Greeting {
        name: "Ann".to_owned(),
        id: "7".to_owned(),
    };

    let back = Text::WelcomeBack {
        name: "Ann".to_owned(),
    };

    assert_eq!(render("en", &greeting), "Hello Ann (7).");
    assert_eq!(render("en", Text::Welcome), "Welcome to Kelson.");
    assert_eq!(render("en", &back), "Welcome back, sent by Ann.");
    assert_eq!(render("ko", &back), "다시 오셨군요. Ann 보냄.");
}

#[test]
fn chooses_by_name() {
    let role = |role: &str| render("en", Text::Role { role: role.into() });

    assert_eq!(role("admin"), "Administrator");
    assert_eq!(role("editor"), "Member");
}

#[test]
fn groups_digits_only_where_asked() {
    let total = |amount| render("en", Text::Total { amount });

    assert_eq!(total(999), "Total: 999");
    assert_eq!(total(1000), "Total: 1,000");
    assert_eq!(total(-1_234_567), "Total: -1,234,567");
    // Beyond what Fluent holds exactly, the digits stay as they are.
    assert_eq!(total(i64::MAX), "Total: 9,223,372,036,854,775,807");
    assert_eq!(total(i64::MIN), "Total: -9,223,372,036,854,775,808");
    assert_eq!(
        render(
            "en",
            Text::Serial {
                serial: "1234567".to_owned()
            }
        ),
        "Serial 1234567."
    );
}

#[test]
fn chooses_by_the_number_before_grouping() {
    let rank = |place| render("en", Text::Rank { place });

    assert_eq!(rank(1000), "The thousandth.");
    assert_eq!(rank(2000), "Number 2,000.");
}

#[test]
fn names_fields_after_keywords() {
    let value = Text::Keyword {
        r#type: "a".to_owned(),
        r#gen: "2".to_owned(),
    };

    assert_eq!(render("en", value), "Type a, gen 2.");
}

#[test]
fn a_language_of_another_list_is_matched_by_its_tag() {
    let others = Languages::new(["fr", "ko-KR"]).expect("a valid list");
    let choose = |tag: &str| others.for_tag(tag).text(Text::StatusPaid);

    assert_eq!(choose("ko-KR"), "결제 완료");
    assert_eq!(choose("fr"), "Paid");
}

#[test]
fn texts_are_values() {
    let paid = Text::StatusPaid;
    let kept = paid.clone();

    assert_eq!(kept, paid);
    assert_ne!(paid, Text::StatusShipped);
    assert_eq!(format!("{paid:?}"), "StatusPaid");
    // A reference renders too, as a template engine passes it.
    let korean = text::languages().for_tag("ko");
    let twice = &&paid;
    assert_eq!(korean.text(twice), "결제 완료");
    assert_eq!(korean.text(&paid), "결제 완료");
    assert_eq!(korean.text(paid), "결제 완료");
}

#[test]
fn lists_the_languages_with_the_default_first() {
    let tags: Vec<&str> = text::languages()
        .iter()
        .map(|language| language.as_str())
        .collect();

    assert_eq!(tags, ["en", "ko"]);
    assert_eq!(text::languages().default_language().as_str(), "en");
    assert_eq!(
        format!("{:?}", text::all()),
        "Texts { languages: Languages([Language(\"en\"), Language(\"ko\")]), .. }"
    );
}
