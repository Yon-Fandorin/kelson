use super::{function_name, prefix_of, snake_case};

#[test]
fn converts_names() {
    assert_eq!(snake_case("NotFound"), "not_found");
    assert_eq!(snake_case("HostIdUnreadable"), "host_id_unreadable");
    assert_eq!(snake_case("HTTPServer"), "http_server");
    assert_eq!(snake_case("V2Missing"), "v2_missing");
    assert_eq!(snake_case("Io"), "io");

    assert_eq!(
        prefix_of("PaymentGatewayError").as_deref(),
        Some("payment_gateway")
    );
    assert_eq!(prefix_of("Order").as_deref(), Some("order"));
    assert_eq!(prefix_of("Error"), None);
}

#[test]
fn makes_function_names() {
    assert_eq!(function_name("read").to_string(), "read");
    assert_eq!(function_name("type").to_string(), "r#type");
    assert_eq!(function_name("self").to_string(), "self_");
}
