use super::*;

#[test]
fn package_style_changes_derived_codes() {
    for (style, expected) in [
        ("snake_case", "payment_gateway_card_expired"),
        ("SCREAMING_SNAKE_CASE", "PAYMENT_GATEWAY_CARD_EXPIRED"),
        ("kebab-case", "payment-gateway-card-expired"),
        ("SCREAMING-KEBAB-CASE", "PAYMENT-GATEWAY-CARD-EXPIRED"),
        ("PascalCase", "PaymentGatewayCardExpired"),
        ("camelCase", "paymentGatewayCardExpired"),
        ("lowercase", "paymentgatewaycardexpired"),
        ("UPPERCASE", "PAYMENTGATEWAYCARDEXPIRED"),
        ("dot.snake_case", "payment_gateway.card_expired"),
        ("dot.camelCase", "paymentGateway.cardExpired"),
    ] {
        let manifest = format!("[package.metadata.kelson.errors]\ncode-style = {style:?}\n");
        let settings = CodeStyle::from_source(&manifest, Span::call_site()).unwrap();
        assert_eq!(
            settings.code("payment_gateway", "card_expired", false),
            expected
        );
    }

    let settings = CodeStyle::from_source("[package]\nname = 'app'", Span::call_site()).unwrap();
    assert_eq!(
        settings.code("payment_gateway", "card_expired", false),
        "payment_gateway.card_expired"
    );
}

#[test]
fn unusable_code_styles_are_rejected() {
    for (line, expected) in [
        (
            "code-style = 'unknown'",
            "unknown error code-style `unknown`",
        ),
        (
            "code-style = 'dot.unknown'",
            "unknown error code-style `dot.unknown`",
        ),
        ("code-style = 1", "error code-style must be a string"),
    ] {
        let manifest = format!("[package.metadata.kelson.errors]\n{line}\n");
        let Err(error) = CodeStyle::from_source(&manifest, Span::call_site()) else {
            panic!("accepted `{line}`")
        };

        assert_eq!(error.to_string(), expected);
    }
}
