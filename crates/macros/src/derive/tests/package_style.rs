use std::{env, process::Command};

use syn::{DeriveInput, parse_quote};

use super::super::expand;

// The parent test sets this variable when it runs the child under the fixture manifest.
const FIXTURE_CHILD: &str = "KELSON_MACROS_FIXTURE_CHILD";

// The child prints this line after its checks.
const FIXTURE_CHECKED: &str = "checked the codes under the fixture manifest";

// `CodeStyle::from_manifest` reads the manifest that Cargo names in the environment. A test cannot
// change its own environment without `unsafe`, so a child process gets a fixture manifest.
#[test]
fn the_package_code_style_reaches_derived_codes_but_not_explicit_ones() {
    let output = Command::new(env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "derive::tests::package_style::expand_under_the_fixture_manifest",
            "--test-threads=1",
            "--nocapture",
        ])
        .env(FIXTURE_CHILD, "1")
        .env(
            "CARGO_MANIFEST_PATH",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/derive/tests/code_style.toml"
            ),
        )
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    // The harness also succeeds when the filter selects no test or the child returns early.
    assert!(
        output.status.success() && stdout.contains(FIXTURE_CHECKED),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "needs a fixture manifest; the test above runs it in a child process"]
fn expand_under_the_fixture_manifest() {
    // A direct run, such as `cargo test -- --ignored`, has no fixture manifest to check.
    if env::var_os(FIXTURE_CHILD).is_none() {
        return;
    }

    let derived_codes: DeriveInput = parse_quote! {
        enum PaymentGatewayError {
            #[error(NotFound, "card expired")]
            CardExpired,
            #[error(InvalidArgument, "invalid", code = "pay.v1-a")]
            Invalid,
        }
    };

    let generated = expand(&derived_codes).unwrap().to_string();
    assert!(
        generated.contains("PAYMENT_GATEWAY_CARD_EXPIRED"),
        "{generated}"
    );
    assert!(generated.contains("pay.v1-a"), "{generated}");

    let explicit_prefix: DeriveInput = parse_quote! {
        #[error(prefix = "billing.v2")]
        enum BillingError {
            #[error(NotFound, "card expired")]
            CardExpired,
        }
    };

    let generated = expand(&explicit_prefix).unwrap().to_string();
    assert!(generated.contains("billing.v2.CARD_EXPIRED"), "{generated}");
    println!("{FIXTURE_CHECKED}");
}
