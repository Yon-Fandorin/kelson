//! Takes the texts of words alone as the `Copy` constants of `Fixed`.

#![cfg(feature = "texts")]

use std::{borrow::Cow, fmt, ptr};

#[expect(dead_code, reason = "the tests take no text of the other variants")]
mod text {
    kelson_i18n::texts!("tests/locales", ["en", "ko"], fixed);
}

// English is the parent of en-GB and Korean the default, so that the two differ.
#[expect(dead_code, reason = "the tests take no text of the other variants")]
mod british {
    kelson_i18n::texts!("tests/partial", ["ko", "en"], partial = ["en-GB"], fixed);
}

#[expect(dead_code, reason = "the tests take no text of the other variants")]
mod referring {
    kelson_i18n::texts!("tests/unused", ["en", "ko"], fixed);
}

use text::{Fixed, Text};

#[test]
fn lends_the_words_of_the_variant_of_the_same_name() {
    let texts = [
        (Fixed::StatusPaid, Text::StatusPaid, ["Paid", "결제 완료"]),
        (
            Fixed::StatusShipped,
            Text::StatusShipped,
            ["Shipped", "배송 중"],
        ),
        // A term gives some of the words.
        (
            Fixed::Welcome,
            Text::Welcome,
            ["Welcome to Kelson.", "Kelson에 오신 것을 환영합니다."],
        ),
    ];

    for (fixed, text, expected) in texts {
        for (language, expected) in text::languages().iter().zip(expected) {
            let words: &'static str = fixed.get(language);
            assert_eq!(words, expected);
            // Both lend the program's own words without copying them.
            assert!(
                matches!(language.text(&text), Cow::Borrowed(lent) if ptr::eq(lent, words)),
                "{text:?}"
            );
        }
    }
}

#[test]
fn a_referenced_message_is_part_of_the_words() {
    let korean = referring::languages().for_tag("ko");

    assert_eq!(
        referring::Fixed::Used.get(korean),
        "앱이 씁니다, 다른 문구가 참조합니다."
    );
}

#[test]
fn a_parent_stands_in_for_a_missing_message() {
    let british = british::languages().for_tag("en-GB");

    assert_eq!(british::Fixed::Color.get(british), "Colour");
    assert_eq!(british::Fixed::Size.get(british), "Size");
}

#[test]
fn is_a_value_that_a_closure_keeps() {
    fn key_traits<T: Copy + fmt::Debug + Eq>() {}

    fn twice(render: impl Fn() -> &'static str) -> [&'static str; 2] {
        [render(), render()]
    }

    key_traits::<Fixed>();
    let key = Fixed::StatusPaid;
    let korean = text::languages().for_tag("ko");

    assert_eq!(twice(move || key.get(korean)), ["결제 완료"; 2]);
    // The closure took a copy.
    assert_eq!(key, Fixed::StatusPaid);
    assert_ne!(key, Fixed::StatusShipped);
}

// Items in a function have no module of their own that `super` could name.
#[test]
fn works_in_a_function() {
    #![expect(dead_code, reason = "the test takes one text")]
    kelson_i18n::texts!("tests/locales", ["en", "ko"], fixed);

    let english = languages().default_language();
    assert_eq!(Fixed::StatusPaid.get(english), "Paid");
}
