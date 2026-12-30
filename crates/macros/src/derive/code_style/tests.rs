use proc_macro2::Span;

use super::CodeStyle;

#[test]
fn an_explicit_prefix_keeps_its_spelling() {
    let settings = CodeStyle::parse("SCREAMING_SNAKE_CASE", Span::call_site()).unwrap();
    assert_eq!(
        settings.code("billing.v2", "card_expired", true),
        "billing.v2.CARD_EXPIRED"
    );
}
