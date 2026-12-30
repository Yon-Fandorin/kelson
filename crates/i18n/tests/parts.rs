//! Takes texts apart into what their translations write and the values that they show.

#![cfg(feature = "texts")]

use kelson_i18n::{Language, Part, t_parts};

// A crate that keeps its texts in another crate names them by a path from `::`.
extern crate self as app;

mod text {
    kelson_i18n::texts!("tests/parts", ["en"], partial = ["ko"]);
}

use text::Text;

// A part as its name, if it is a value, and what it shows.
type Piece = (Option<&'static str>, String);

fn english() -> Language {
    text::languages().default_language()
}

fn pieces(parts: Vec<Part>) -> Vec<Piece> {
    parts
        .into_iter()
        .map(|part| match part {
            Part::Literal(text) => (None, text.into_owned()),
            Part::Value { name, text, .. } => (Some(name), text),
        })
        .collect()
}

fn words(text: &str) -> Piece {
    (None, text.to_owned())
}

fn value(name: &'static str, text: &str) -> Piece {
    (Some(name), text.to_owned())
}

#[test]
fn a_chosen_branch_gives_words_and_values_like_the_text_around_it() {
    let choice = |count: i64| pieces(t_parts!(english(), Text::Choice, count, total = 9));

    assert_eq!(
        choice(1),
        [
            words("Files: one of "),
            value("total", "9"),
            words(" left.")
        ]
    );
    assert_eq!(
        choice(3),
        [
            words("Files: "),
            value("count", "3"),
            words(" of "),
            value("total", "9"),
            words(" left."),
        ]
    );
}

#[test]
fn a_value_that_only_chooses_has_no_part() {
    let tasks = |count: i64| pieces(t_parts!(english(), Text::OnlyChooses, count));

    assert_eq!(tasks(1), [words("One task left.")]);
    assert_eq!(tasks(5), [words("Tasks left.")]);
}

#[test]
fn a_number_is_one_part_with_its_sign_and_commas() {
    let total = |amount: i64| pieces(t_parts!(english(), Text::Grouped, amount));
    let around = |shown| [words("Total: "), value("amount", shown), words(" won")];

    assert_eq!(total(-1_234_567), around("-1,234,567"));
    assert_eq!(total(999), around("999"));
    assert_eq!(
        pieces(t_parts!(english(), Text::Plain, amount = -1_234_567)),
        around("-1234567")
    );
}

// Braces, a reference, a term and a second `NUMBER` each surround the value alone.
#[test]
fn a_value_alone_inside_number_keeps_its_name() {
    let amount = value("amount", "1,234,567");

    assert_eq!(
        pieces(t_parts!(english(), Text::Wrapped, amount = 1_234_567)),
        [
            amount.clone(),
            words(", "),
            amount.clone(),
            words(", "),
            amount.clone(),
            words(", "),
            amount,
        ]
    );
}

// The commas go across the value and the words, so no part of the result is the value.
#[test]
fn a_value_grouped_together_with_words_is_literal() {
    assert_eq!(
        pieces(t_parts!(english(), Text::Mixed, amount = 12)),
        [words("Year 12,000.")]
    );
}

#[test]
fn a_value_passed_to_a_term_has_the_name_that_the_text_gives_it() {
    assert_eq!(
        pieces(t_parts!(english(), Text::Badge, n = 3)),
        [words("Inbox ["), value("n", "3"), words("]")]
    );
}

#[test]
fn what_a_file_passes_to_a_term_is_literal() {
    assert_eq!(
        pieces(t_parts!(english(), Text::FixedBadge, total = 9)),
        [words("Inbox [5] of "), value("total", "9")]
    );
}

#[test]
fn a_value_of_a_referenced_message_is_a_value() {
    assert_eq!(
        pieces(t_parts!(english(), Text::Title, name = "Ann")),
        [words("Open "), value("name", "Ann"), words("'s box.")]
    );
}

#[test]
fn a_value_shown_twice_is_two_parts() {
    assert_eq!(
        pieces(t_parts!(english(), Text::Twice, name = "Ann")),
        [
            value("name", "Ann"),
            words(" and "),
            value("name", "Ann"),
            words(" again"),
        ]
    );
}

#[test]
fn values_side_by_side_have_nothing_between_them() {
    assert_eq!(
        pieces(t_parts!(english(), Text::Beside, first = "a", second = "b")),
        [value("first", "a"), value("second", "b")]
    );
}

#[test]
fn each_language_orders_the_values_its_own_way() {
    let order = |tag| {
        let language = text::languages().for_tag(tag);

        pieces(t_parts!(
            language,
            Text::Order,
            user = "Ann",
            file = "a.txt"
        ))
    };

    assert_eq!(
        order("en"),
        [
            value("user", "Ann"),
            words(" moved "),
            value("file", "a.txt"),
            words("."),
        ]
    );
    assert_eq!(
        order("ko"),
        [
            value("file", "a.txt"),
            words(" 파일을 "),
            value("user", "Ann"),
            words("님이 옮겼습니다."),
        ]
    );
}

#[test]
fn what_a_value_holds_is_not_read_again() {
    // The values include braces, a Fluent reference and the marks used in compiled texts.
    for held in ["Ann {x}", "{ -brand }", "\u{0}\u{1}\u{3}\u{8}"] {
        assert_eq!(
            pieces(t_parts!(english(), Text::Echo, name = held)),
            [words("Value: "), value("name", held), words(".")]
        );
    }
}

#[test]
fn an_empty_value_is_still_a_part() {
    assert_eq!(
        pieces(t_parts!(english(), Text::Echo, name = "")),
        [words("Value: "), value("name", ""), words(".")]
    );
}

#[test]
fn a_value_has_the_name_of_its_field() {
    assert_eq!(
        pieces(t_parts!(
            english(),
            Text::Names,
            user_name = "Ann",
            r#type = "a"
        )),
        [
            value("user_name", "Ann"),
            words(" has "),
            value("type", "a"),
            words("."),
        ]
    );
}

// A term, quoted values, a chosen branch and a number from the file stand between words.
#[test]
fn words_from_every_source_are_one_literal() {
    let joined = |n: i64| pieces(t_parts!(english(), Text::Joined, n));

    assert_eq!(joined(0), [words("A Kelson B C D none F 1,234,567 G")]);
    assert_eq!(joined(2), [words("A Kelson B C D E F 1,234,567 G")]);
}

#[test]
fn escaped_control_characters_join_the_words_around_them() {
    let control = |n: i64| pieces(t_parts!(english(), Text::Control, n));

    assert_eq!(control(1), [words("a\u{1}b\u{0}c")]);
    assert_eq!(control(2), [words("a\u{1}b\u{8}c")]);
}

#[test]
fn a_grouped_text_that_turns_out_empty_adds_no_literal() {
    for flag in ["on", "off"] {
        assert_eq!(
            pieces(t_parts!(
                english(),
                Text::Hollow,
                first = "a",
                flag,
                second = "b"
            )),
            [value("first", "a"), value("second", "b")]
        );
    }
}

#[test]
fn an_integer_beyond_i64_is_written_as_t_writes_it() {
    let english = english();

    assert_eq!(
        pieces(t_parts!(english, Text::Grouped, amount = u64::MAX)),
        [
            words("Total: "),
            value("amount", "18,446,744,073,709,551,615"),
            words(" won"),
        ]
    );
    assert_eq!(
        pieces(t_parts!(english, Text::Wrapped, amount = i128::MIN))[0],
        value(
            "amount",
            "-170,141,183,460,469,231,731,687,303,715,884,105,728"
        )
    );
}

#[test]
fn t_parts_takes_what_t_takes() {
    struct Notice {
        title: Text,
    }

    fn label() -> Text {
        Text::Fixed
    }

    let english = english();
    let notice = Notice { title: Text::Fixed };
    let title = label();
    let name = "Ann";
    let fixed = [words("Words alone.")];
    let echo = [words("Value: "), value("name", "Ann"), words(".")];

    assert_eq!(pieces(t_parts!(english, Text::Fixed)), fixed);
    assert_eq!(pieces(t_parts!(english, ::app::text::Text::Fixed,)), fixed);
    assert_eq!(pieces(t_parts!(english, title)), fixed);
    assert_eq!(pieces(t_parts!(english, notice.title,)), fixed);
    assert_eq!(pieces(t_parts!(english, label())), fixed);
    assert_eq!(pieces(t_parts!(english, Text::Echo, name)), echo);
    assert_eq!(pieces(t_parts!(&english, Text::Echo, name = "Ann",)), echo);
    assert_eq!(
        pieces(t_parts!(english, ::app::text::Text::Echo, name = "Ann")),
        echo
    );
    assert_eq!(
        pieces(t_parts!(english, Text::Echo { name: "Ann".into() })),
        echo
    );
    // `t_parts!` borrows a stored text.
    assert_eq!(title, notice.title);
}
