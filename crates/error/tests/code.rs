//! Code grammar, prefixes, message keys, and status overrides.

use kelson_error::{Code, CodeInfo, Kind, is_valid_code};

#[test]
fn validates_codes() {
    assert!(is_valid_code("order.not_found"));
    assert!(is_valid_code("kelson.http.payload_too_large"));
    assert!(is_valid_code("order2.v2_missing"));
    assert!(is_valid_code("ORDER_NOT_FOUND"));
    assert!(is_valid_code("PAY-0042"));
    assert!(is_valid_code("404"));

    assert!(!is_valid_code(""));
    assert!(!is_valid_code("_order"));
    assert!(!is_valid_code("order..x"));
    assert!(!is_valid_code("order.-found"));
    assert!(!is_valid_code("order."));
    assert!(!is_valid_code("order-"));
    assert!(!is_valid_code("order x"));
    assert!(!is_valid_code("order/x"));
    assert!(!is_valid_code("order\n"));
    assert!(!is_valid_code("주문"));
}

#[test]
fn message_keys_distinguish_code_styles() {
    assert_eq!(
        Code::new("order.not_found").message_key(),
        "order-not_found"
    );
    assert_eq!(
        Code::new("order.not-found").message_key(),
        "order-not--found"
    );
    assert_eq!(Code::new("404").message_key(), "code---404");
    assert_eq!(
        Code::new("ORDER_NOT_FOUND").message_key(),
        "ORDER_NOT_FOUND"
    );
}

#[test]
fn prefix_is_the_part_before_the_first_dot() {
    assert_eq!(Code::new("order.not_found").prefix(), "order");
    assert_eq!(Code::new("kelson.http.closed").prefix(), "kelson");
    assert_eq!(Code::new("404").prefix(), "404");
}

#[test]
fn code_info_ignores_statuses_outside_the_error_range() {
    let info = CodeInfo::new("order.missing", Kind::NotFound, "missing");
    assert_eq!(info.with_status(399).status, 404);
    assert_eq!(info.with_status(599).status, 599);
    assert_eq!(info.with_status(422).with_status(600).status, 422);
}
