//! Checks rule codes, messages and pointers in validation responses.

use kelson_error::{Error, RenderContext, Renderer};
use serde_json::json;
use validator::Validate;

use super::fixture::invalid_signup;

#[test]
fn must_match_hides_both_inputs_even_with_a_custom_code() {
    let error = Error::from(invalid_signup().validate().unwrap_err());
    let renderer = Renderer::new();
    let rendered = renderer.render(&error, &RenderContext::new());
    let violations = json!([
        {"pointer": "/confirmation", "code": "validation.must_match"},
        {"pointer": "/repeated", "code": "validation.mismatch"},
    ]);

    assert_eq!(renderer.http_body(&rendered)["errors"], violations);
}

#[test]
fn custom_messages_reach_the_http_body() {
    #[derive(Validate)]
    struct Profile {
        #[validate(length(min = 1, message = "Enter a name."))]
        name: String,
    }

    let profile = Profile {
        name: String::new(),
    };
    let error = Error::from(profile.validate().unwrap_err());
    let renderer = Renderer::new();
    let rendered = renderer.render(&error, &RenderContext::new());
    let body = renderer.http_body(&rendered);

    assert_eq!(body["errors"][0]["detail"], "Enter a name.");
}

#[test]
fn rule_names_become_stable_codes() {
    for (rule, code) in [
        ("Bad-Rule.V2", "validation.bad_rule_v2"),
        ("2fa", "validation.r2fa"),
    ] {
        let mut errors = validator::ValidationErrors::new();
        errors.add("field", validator::ValidationError::new(rule));
        let error = Error::from(errors);
        let violation = error.violations().unwrap().iter().next().unwrap();
        assert_eq!(violation.code, code, "{rule}");
    }
}

#[derive(Validate)]
#[validate(schema(function = "check_order", skip_on_field_errors = false))]
struct Order {
    #[validate(nested)]
    address: Address,
    #[validate(nested)]
    items: Vec<Item>,
}

#[derive(Validate)]
#[validate(schema(function = "check_address", skip_on_field_errors = false))]
struct Address {
    #[validate(length(min = 1))]
    r#type: String,
}

#[derive(Validate)]
struct Item {
    #[validate(range(min = 1))]
    qty: u32,
}

fn check_order(_: &Order) -> Result<(), validator::ValidationError> {
    Err(validator::ValidationError::new("order"))
}

fn check_address(_: &Address) -> Result<(), validator::ValidationError> {
    Err(validator::ValidationError::new("address"))
}

#[test]
fn pointers_follow_nesting_with_rust_names() {
    let order = Order {
        address: Address {
            r#type: String::new(),
        },
        items: vec![Item { qty: 1 }, Item { qty: 0 }],
    };

    let error = Error::from(order.validate().unwrap_err());
    let violations = error.violations().unwrap();
    let mut pointers: Vec<_> = violations.iter().map(|v| v.pointer.as_str()).collect();
    pointers.sort_unstable();
    assert_eq!(pointers, ["", "/address", "/address/type", "/items/1/qty"]);

    let range = violations
        .iter()
        .find(|v| v.code == "validation.range")
        .unwrap();
    assert_eq!(json!(range.args), json!({"min": 1}));
}

#[test]
fn list_pointers_start_at_the_input_and_keep_every_index() {
    let items = vec![Item { qty: 1 }, Item { qty: 0 }];
    let single = items.validate().unwrap_err();
    let nested = vec![vec![], items].validate().unwrap_err();
    let renderer = Renderer::new();

    for (errors, expected) in [(single, "/1/qty"), (nested, "/1/1/qty")] {
        let error = Error::from(errors);
        let rendered = renderer.render(&error, &RenderContext::new());
        let http = renderer.http_body(&rendered);

        assert_eq!(http["errors"][0]["pointer"], expected);
        assert!(error.to_string().contains(expected));
        assert!(!error.to_string().contains("_tmp_validator"));
    }
}

#[test]
fn a_scalar_named_like_the_list_marker_keeps_its_pointer() {
    #[derive(Validate)]
    struct Input {
        #[validate(range(min = 1))]
        _tmp_validator: u32,
    }

    let input = Input { _tmp_validator: 0 };
    let error = Error::from(input.validate().unwrap_err());
    let violation = error.violations().unwrap().iter().next().unwrap();
    assert_eq!(violation.pointer, "/_tmp_validator");
}
