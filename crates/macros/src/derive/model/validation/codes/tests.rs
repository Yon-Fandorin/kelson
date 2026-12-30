use super::is_valid_code;

#[test]
fn validates_code_segments() {
    for code in [
        "order.not_found",
        "kelson.http.payload_too_large",
        "order2.v2_missing",
        "ORDER_NOT_FOUND",
        "PAY-0042",
        "404",
    ] {
        assert!(is_valid_code(code), "{code}");
    }

    for code in ["", "_order", "order..x", "order.-found", "order.", "order-"] {
        assert!(!is_valid_code(code), "{code}");
    }
}
