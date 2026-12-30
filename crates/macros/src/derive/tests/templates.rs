use syn::parse_quote;

use super::support::{error, expand};

#[test]
fn accepts_log_only_pointers_and_public_padding() {
    let input = parse_quote! {
        enum OrderError {
            #[error(NotFound, "{id:p}", message = "{id:p>4}", help = "{id:?>4}")]
            Missing { id: u32 },
            #[error(Internal, "{id:p}")]
            Failed { id: u32 },
        }
    };

    expand(&input).unwrap();
}

#[test]
fn reports_missing_fields_with_combining_marks() {
    let message = error(parse_quote! {
        #[error(NotFound, "{x\u{301}}", code = "item.missing")]
        struct Missing { x: u32 }
    });

    assert_eq!(message, "there is no field named `x\u{301}`");
}

#[test]
fn reports_repeated_raw_prefix_as_syntax() {
    let message = error(parse_quote! {
        #[error(NotFound, "{r#r#type}", code = "item.missing")]
        struct Missing { r#type: u32 }
    });

    assert!(message.contains("only field names"), "{message}");
    assert!(!message.contains("there is no field named"), "{message}");
}

#[test]
fn rejects_private_fields_and_formatting_in_public_text() {
    for (attribute, reason) in [
        (quote::quote!("{id:?}"), "debug formatting"),
        (quote::quote!("{id:p}"), "pointer formatting"),
        (
            quote::quote!("missing", message = "{id:#018p }"),
            "pointer formatting",
        ),
        (
            quote::quote!("missing", help = "{id:>20p}"),
            "pointer formatting",
        ),
        (quote::quote!("missing at {trace}"), "a backtrace"),
        (quote::quote!("missing {secret}"), "field marked `skip`"),
        (quote::quote!("missing", help = "{source}"), "source error"),
    ] {
        let message = error(parse_quote! {
            enum OrderError {
                #[error(NotFound, #attribute)]
                Missing {
                    id: u32,
                    trace: &'static (std::backtrace::r#Backtrace),
                    #[r#error(skip)]
                    secret: String,
                    source: std::io::Error,
                },
            }
        });

        assert!(message.contains(reason), "{message}");
    }
}

#[test]
fn rejects_tuple_fields_in_public_text() {
    for attribute in [
        quote::quote!("missing {0}"),
        quote::quote!("missing", message = "{0}"),
        quote::quote!("missing", help = "{0}"),
    ] {
        let message = error(parse_quote! {
            enum OrderError {
                #[error(NotFound, #attribute)]
                Missing(u32),
            }
        });

        assert!(message.contains("uses a tuple field"), "{message}");
    }
}

#[test]
fn rejects_displaying_an_optional_source() {
    for (attribute, expected) in [
        (
            quote::quote!(Internal, "failed: {source}"),
            "`{source}` is an `Option` source",
        ),
        (
            quote::quote!(NotFound, "failed: {source:>8}", message = "failed"),
            "`{source}` is an `Option` source",
        ),
        // Public text is rejected for naming the source at all.
        (
            quote::quote!(NotFound, "failed: {source}"),
            "uses the source error",
        ),
    ] {
        let message = error(parse_quote! {
            enum StartError {
                #[error(#attribute)]
                Failed { source: Option<std::io::Error> },
            }
        });

        assert!(message.contains(expected), "{message}");
    }

    let message = error(parse_quote! {
        enum StartError {
            #[error(Internal, "failed: {0}")]
            Failed(#[source] Option<std::io::Error>),
        }
    });

    assert!(
        message.starts_with("`{0}` is an `Option` source"),
        "{message}"
    );
}

#[test]
fn accepts_debug_formatting_of_an_optional_source_in_log_text() {
    let input = parse_quote! {
        enum StartError {
            #[error(Internal, "failed: {source:?}")]
            Failed { source: Option<std::io::Error> },
        }
    };

    expand(&input).unwrap();
}

#[test]
fn checks_placeholders_in_internal_help() {
    let message = error(parse_quote! {
        enum StoreError {
            #[error(Internal, "write failed", help = "retry {attempts} times")]
            Write,
        }
    });

    assert_eq!(message, "there is no field named `attempts`");
}
