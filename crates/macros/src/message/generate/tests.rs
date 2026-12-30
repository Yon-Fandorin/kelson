use quote::quote;
use syn::parse_quote;

use super::{Kind, generate};

#[test]
fn command_can_opt_out_of_the_journal() {
    let input = parse_quote!(
        #[command(topic = "mail.send", durable = false)]
        struct SendMail;
    );
    let generated = generate(&input, Kind::Command).unwrap().to_string();
    let durable = quote!(
        const DURABLE: bool = false;
    );
    assert!(generated.contains(&durable.to_string()), "{generated}");
}

#[test]
fn event_reads_distinct_options_across_attributes_and_a_raw_name() {
    let input = parse_quote!(
        #[event(topic = "order.paid", version = 1)]
        #[r#event(concurrency = 1, retry(max = 1))]
        struct Paid;
    );
    let generated = generate(&input, Kind::Event).unwrap().to_string();
    assert!(generated.contains("CONCURRENCY"), "{generated}");
    let retry_max = quote!(
        const RETRY_MAX: u32 = 1u32;
    )
    .to_string();
    assert!(generated.contains(&retry_max), "{generated}");
}

#[test]
fn command_reads_a_key_and_retry_across_attributes_and_a_raw_name() {
    let input = parse_quote!(
        #[command(topic = "order.place")]
        #[r#command(key = id, retry(max = 3))]
        struct Place {
            id: u64,
        }
    );
    let generated = generate(&input, Kind::Command).unwrap().to_string();
    let key_method = quote!(
        fn key(&self) -> ::core::option::Option<::std::string::String> {
            ::core::option::Option::Some(::std::string::ToString::to_string(&self.id))
        }
    )
    .to_string();
    assert!(generated.contains(&key_method), "{generated}");
    let retry_max = quote!(
        const RETRY_MAX: u32 = 3u32;
    )
    .to_string();
    assert!(generated.contains(&retry_max), "{generated}");
}
