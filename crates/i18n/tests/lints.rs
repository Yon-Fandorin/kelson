//! The generated code raises no warning in an app that turns every lint on, and compiles where
//! the app forbids the lints that apps forbid most.

#![cfg(feature = "texts")]
#![forbid(
    unreachable_patterns,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used
)]
#![deny(
    warnings,
    future_incompatible,
    nonstandard_style,
    rust_2018_idioms,
    unused,
    missing_copy_implementations,
    missing_debug_implementations,
    missing_docs,
    single_use_lifetimes,
    trivial_casts,
    trivial_numeric_casts,
    unreachable_pub,
    unused_qualifications,
    clippy::all,
    clippy::pedantic,
    clippy::nursery,
    clippy::absolute_paths,
    clippy::allow_attributes,
    clippy::allow_attributes_without_reason,
    clippy::arithmetic_side_effects,
    clippy::shadow_unrelated,
    clippy::str_to_string
)]
#![allow(
    clippy::blanket_clippy_restriction_lints,
    reason = "the restriction group is denied around the generated code alone"
)]

use core::hint::black_box;

use kelson_i18n::t;

/// The texts of the app, in a public module, where `missing_docs` looks at them.
#[deny(clippy::restriction)]
#[expect(clippy::inline_modules, reason = "the test is one file")]
pub mod text {
    kelson_i18n::texts!("tests/locales", ["en", "ko"], fixed);
}

// This module is private, unlike `text`, so that rustc reports what nothing takes.
// `Text::Size` is taken only as its constant and `Text::Color` only as itself, whose constant
// is then no warning either.
#[expect(clippy::inline_modules, reason = "the test is one file")]
mod taken {
    kelson_i18n::texts!("tests/partial", ["en", "ko"], partial = ["en-GB"], fixed);
}

// The app takes no text of this module, as one that only translates errors does with a folder
// that another crate shares.
#[expect(clippy::inline_modules, reason = "the test is one file")]
mod untaken {
    kelson_i18n::texts!("tests/unused", ["en", "ko"], fixed);
}

use text::Text;

#[test]
fn all_alone_reports_no_unused_variant() {
    black_box(untaken::all());
}

#[test]
fn a_constant_is_a_use_of_its_text() {
    let english = taken::languages().default_language();

    assert_eq!(taken::Fixed::Size.get(english), "Size");
    assert_eq!(english.text(taken::Text::Color), "Color");
    assert_eq!(t!(english, taken::Text::Label, count = 1_u8), "One Color");
}

#[test]
fn renders_under_every_lint() {
    let korean = text::languages().for_tag("ko");
    let name = "Ann";

    black_box([
        korean.text(Text::TasksLeft { count: 1 }),
        t!(korean, Text::Greeting, name, id = 1_u32),
        t!(korean, Text::Total, amount = name.len()),
        t!(korean, Text::Welcome),
        t!(korean, Text::WelcomeBack, name),
        t!(korean, Text::Signature, name),
        t!(korean, Text::Role, role = "admin"),
        t!(korean, Text::Rank, place = 1_u8),
        t!(korean, Text::Serial, serial = 1_u8),
        t!(korean, Text::Keyword, r#type = 1_u8, r#gen = 1_u8),
        t!(korean, Text::StatusPaid),
        t!(korean, Text::StatusShipped),
    ]);
}
