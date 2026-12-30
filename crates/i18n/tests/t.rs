//! `t!` converts values into the fields of a text.

#![cfg(feature = "texts")]

use std::borrow::Cow;

use kelson_i18n::{Language, t};

// A crate that keeps its texts in another crate names them by a path from `::`.
extern crate self as app;

#[expect(dead_code, reason = "these tests take only some of the shared texts")]
mod text {
    kelson_i18n::texts!("tests/locales", ["en", "ko"]);
}

use text::Text;

fn english() -> Language {
    text::languages().default_language()
}

#[test]
fn takes_every_integer_width() {
    let english = english();
    macro_rules! check {
        ($($value:expr),*) => {$(
            assert_eq!(t!(english, Text::TasksLeft, count = $value), "7 tasks left.");
            assert_eq!(t!(english, Text::Serial, serial = $value), "Serial 7.");
        )*};
    }

    check!(
        7_i8, 7_i16, 7_i32, 7_i64, 7_i128, 7_isize, 7_u8, 7_u16, 7_u32, 7_u64, 7_u128, 7_usize
    );
    let seven = 7_u32;
    assert_eq!(
        t!(english, Text::TasksLeft, count = &seven),
        "7 tasks left."
    );
}

#[test]
fn takes_strings_of_each_kind() {
    let english = english();
    let owned = String::from("Ann");
    let borrowed: &str = "Ann";
    let cow: Cow<'_, str> = Cow::Borrowed("Ann");
    macro_rules! check {
        ($($name:expr),*) => {$(
            assert_eq!(t!(english, Text::Greeting, name = $name, id = 1), "Hello Ann (1).");
        )*};
    }

    check!(
        borrowed,
        &borrowed,
        &owned,
        &cow,
        cow.clone(),
        "Ann",
        owned.clone()
    );
    assert_eq!(
        t!(english, Text::Greeting, name = owned, id = 1),
        "Hello Ann (1)."
    );
}

#[test]
fn writes_integers_beyond_i64_digit_for_digit() {
    let english = english();

    assert_eq!(
        t!(english, Text::TasksLeft, count = u64::MAX),
        "18446744073709551615 tasks left."
    );
    assert_eq!(
        t!(english, Text::Total, amount = u128::MAX),
        "Total: 340,282,366,920,938,463,463,374,607,431,768,211,455"
    );
    assert_eq!(
        t!(english, Text::Total, amount = i128::MIN),
        "Total: -170,141,183,460,469,231,731,687,303,715,884,105,728"
    );
    assert_eq!(
        t!(english, Text::Serial, serial = u64::MAX),
        "Serial 18446744073709551615."
    );
}

#[test]
fn a_name_alone_stands_for_itself() {
    let english = english();
    let name = "Ann";
    let id = 7_u8;
    let r#type = "a";
    let r#gen = 2;

    assert_eq!(t!(english, Text::Greeting, name, id), "Hello Ann (7).");
    assert_eq!(t!(english, Text::Greeting, id, name,), "Hello Ann (7).");
    assert_eq!(t!(english, Text::Greeting, name, id = 8), "Hello Ann (8).");
    assert_eq!(t!(english, Text::Keyword, r#type, r#gen), "Type a, gen 2.");
    assert_eq!(
        t!(english, Text::Keyword, r#type = u64::MAX, r#gen),
        "Type 18446744073709551615, gen 2."
    );
}

#[test]
fn renders_a_text_that_is_already_a_value() {
    struct Notice {
        title: Text,
    }

    fn label(paid: bool) -> Text {
        if paid {
            Text::StatusPaid
        } else {
            Text::StatusShipped
        }
    }

    let english = english();
    let notice = Notice { title: label(true) };
    let title = label(false);
    let borrowed = &notice;

    assert_eq!(t!(english, notice.title), "Paid");
    assert_eq!(t!(english, borrowed.title,), "Paid");
    assert_eq!(t!(english, title), "Shipped");
    assert_eq!(t!(english, label(true)), "Paid");
    assert_eq!(t!(english, text::Text::StatusPaid), "Paid");
    assert_eq!(
        t!(
            english,
            Text::Greeting {
                name: "A".into(),
                id: "1".into()
            }
        ),
        "Hello A (1)."
    );
    assert_eq!(t!(english, Text::StatusPaid), "Paid");
    // `t!` borrows a stored text.
    assert_eq!(notice.title, Text::StatusPaid);
    assert_eq!(title, Text::StatusShipped);
}

#[test]
fn takes_a_path_from_the_crate_root() {
    let english = english();
    let id = 7_u8;

    assert_eq!(
        t!(english, ::app::text::Text::TasksLeft, count = 3),
        "3 tasks left."
    );
    assert_eq!(
        t!(english, ::app::text::Text::Greeting, name = "Ann", id),
        "Hello Ann (7)."
    );
    assert_eq!(t!(english, ::app::text::Text::StatusPaid), "Paid");
    assert_eq!(t!(english, ::app::text::Text::StatusPaid,), "Paid");
}

#[test]
fn a_value_may_use_names_that_the_macro_uses() {
    let english = english();
    let overflow = "Ann";
    let text = 3;

    assert_eq!(
        t!(english, Text::Greeting, name = overflow, id = text),
        "Hello Ann (3)."
    );
}
