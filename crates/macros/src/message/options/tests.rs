//! Covers topic characters, attribute placement, and option diagnostics in message derives.

use quote::{ToTokens, quote};
use syn::{DeriveInput, parse_quote};

use super::{Kind, parse_options};

fn event(topic: &str) -> DeriveInput {
    parse_quote!(
        #[event(topic = #topic)]
        struct Paid;
    )
}

fn command(topic: &str) -> DeriveInput {
    parse_quote!(
        #[command(topic = #topic)]
        struct Cancel;
    )
}

// Returns the error message the derive reports for `input`.
fn error(input: &DeriveInput, kind: Kind) -> String {
    match parse_options(input, kind) {
        Ok(_) => panic!("expected a compile error for {}", input.to_token_stream()),
        Err(error) => error.to_string(),
    }
}

#[test]
fn event_and_command_topics_reject_unicode_noncharacters() {
    for ch in [
        '\u{fdd0}',
        '\u{fdef}',
        '\u{fffe}',
        '\u{ffff}',
        '\u{1fffe}',
        '\u{10ffff}',
    ] {
        let topic = format!("order{ch}paid");
        for (input, kind) in [
            (event(&topic), Kind::Event),
            (command(&topic), Kind::Command),
        ] {
            let message = error(&input, kind);
            assert!(
                message.contains("Unicode noncharacter"),
                "U+{:X}: {message}",
                ch as u32
            );
        }
    }
}

#[test]
fn event_and_command_topics_reject_control_characters() {
    for topic in ["order\npaid", "order.cancel\u{9f}"] {
        for (input, kind) in [(event(topic), Kind::Event), (command(topic), Kind::Command)] {
            let message = error(&input, kind);
            assert!(message.contains("control character"), "{message}");
        }
    }
}

#[test]
fn request_methods_accept_control_characters_and_noncharacters() {
    for method in ["order\nget", "order\u{fffe}get"] {
        let input: DeriveInput = parse_quote!(
            #[request(method = #method, response = u64)]
            struct Get(u64);
        );
        if let Err(error) = parse_options(&input, Kind::Request) {
            panic!("{method:?}: {error}");
        }
    }
}

#[test]
fn event_attributes_are_rejected_on_fields() {
    for input in [
        parse_quote!(
            #[event(topic = "order.paid")]
            struct Paid {
                #[event(key = id)]
                id: u64,
            }
        ),
        parse_quote!(
            #[event(topic = "order.changed")]
            enum Changed {
                Paid {
                    #[event(key = id)]
                    id: u64,
                },
            }
        ),
    ] {
        assert_eq!(
            error(&input, Kind::Event),
            "put #[event(...)] on the message type"
        );
    }
}

#[test]
fn command_attributes_are_rejected_on_variants() {
    let input = parse_quote!(
        #[command(topic = "mail.send")]
        enum SendMail {
            #[command(version = 2)]
            Now,
        }
    );
    assert_eq!(
        error(&input, Kind::Command),
        "put #[command(...)] on the message type"
    );
}

#[test]
fn request_attributes_are_rejected_on_type_parameters() {
    let input = parse_quote!(
        #[request(method = "order.get", response = u64)]
        struct Get<#[request(concurrency = 1)] T>(T);
    );
    assert_eq!(
        error(&input, Kind::Request),
        "put #[request(...)] on the message type"
    );
}

#[test]
fn routes_are_required() {
    for (input, kind, expected) in [
        (
            parse_quote!(
                #[event(version = 1)]
                struct Paid;
            ),
            Kind::Event,
            "missing topic",
        ),
        (
            parse_quote!(
                #[request(response = u64)]
                struct Get;
            ),
            Kind::Request,
            "missing method",
        ),
    ] {
        assert_eq!(error(&input, kind), expected);
    }
}

#[test]
fn blank_routes_are_rejected() {
    // The last one is an ideographic space.
    for route in ["", "   ", "\u{3000}"] {
        for (input, kind) in [
            (event(route), Kind::Event),
            (command(route), Kind::Command),
            (
                parse_quote!(
                    #[request(method = #route, response = u64)]
                    struct Get;
                ),
                Kind::Request,
            ),
        ] {
            assert_eq!(
                error(&input, kind),
                "expected a nonempty route",
                "{route:?}"
            );
        }
    }
}

#[test]
fn event_rejects_zero_version() {
    let input = parse_quote!(
        #[event(topic = "order.paid", version = 0)]
        struct Paid;
    );
    assert_eq!(error(&input, Kind::Event), "version must be positive");
}

#[test]
fn request_rejects_zero_concurrency() {
    let input = parse_quote!(
        #[request(method = "order.get", response = u64, concurrency = 0)]
        struct Get;
    );
    assert_eq!(error(&input, Kind::Request), "concurrency must be positive");
}

#[test]
fn command_rejects_unknown_retry_option() {
    let input = parse_quote!(
        #[command(topic = "mail.send", retry(other = 1))]
        struct SendMail;
    );
    assert_eq!(error(&input, Kind::Command), "expected retry(max = N)");
}

#[test]
fn command_rejects_duplicate_retry_max() {
    let input = parse_quote!(
        #[command(topic = "mail.send", retry(max = 1, max = 2))]
        struct SendMail;
    );
    assert_eq!(error(&input, Kind::Command), "expected retry(max = N)");
}

#[test]
fn request_rejects_queue_only_options() {
    for option in [
        quote!(key = id),
        quote!(retry(max = 1)),
        quote!(durable = false),
    ] {
        let input = parse_quote!(
            #[request(method = "order.get", response = u64, #option)]
            struct Get {
                id: u64,
            }
        );
        assert_eq!(
            error(&input, Kind::Request),
            "unsupported message option",
            "{option}"
        );
    }
}

#[test]
fn event_rejects_duplicate_version_across_attributes() {
    let input = parse_quote!(
        #[event(topic = "order.paid", version = 1)]
        #[event(version = 2)]
        struct Paid;
    );
    assert_eq!(error(&input, Kind::Event), "duplicate message option");
}
