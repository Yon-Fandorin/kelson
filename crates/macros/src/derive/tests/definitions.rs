use syn::{DeriveInput, parse_quote};

use super::support::{error, expand};

#[test]
fn struct_diagnostics_suggest_a_complete_definition() {
    for input in [
        parse_quote!(
            struct Missing;
        ),
        parse_quote!(
            #[error(NotFound)]
            struct Missing;
        ),
        parse_quote!(
            #[error("missing")]
            struct Missing;
        ),
    ] {
        let message = error(input);
        assert!(
            message.contains(r#"#[error(NotFound, "order not found", code = "order.not_found")]"#),
            "{message}"
        );
        assert!(!message.contains("transparent"), "{message}");
    }
}

#[test]
fn rejects_generic_types() {
    let message = error(parse_quote! {
        enum LookupError<K> { #[error(NotFound, "missing")] Missing { key: K } }
    });

    assert!(
        message.contains("does not support generic types"),
        "{message}"
    );
}

#[test]
fn rejects_empty_enums() {
    let message = error(parse_quote! { enum NothingError {} });
    assert_eq!(message, "an error enum needs at least one variant");
}

#[test]
fn rejects_duplicate_options() {
    let message = error(parse_quote! {
        enum OrderError {
            #[error(NotFound, "missing", help = "a", help = "b")]
            Missing,
        }
    });

    assert_eq!(message, "`help` is given more than once");

    let message = error(parse_quote! {
        enum OrderError {
            #[error(status = 410)]
            #[error(NotFound, "missing")]
            Missing,
        }
    });

    assert_eq!(message, "use one `#[error(..)]` per variant");
}

#[test]
fn rejects_unknown_options() {
    for (input, expected) in [
        (
            parse_quote! {
                #[error(prefx = "orders")]
                enum OrderError {
                    #[error(NotFound, "missing")]
                    Missing,
                }
            },
            "unknown option `prefx`",
        ),
        (
            parse_quote! {
                enum OrderError {
                    #[error(NotFound, "missing", stats = 410)]
                    Missing,
                }
            },
            "unknown option `stats`",
        ),
        (
            parse_quote! {
                enum OrderError {
                    #[error(NotFound, "missing")]
                    Missing { #[error(skipped)] email: String },
                }
            },
            "unknown field option",
        ),
        (
            parse_quote! {
                enum OrderError {
                    #[error(NotFound, "missing")]
                    Missing { #[error(skip = true)] email: String },
                }
            },
            "unknown field option",
        ),
    ] {
        let message = error(input);
        assert!(message.starts_with(expected), "{message}");
    }
}

#[test]
fn reports_every_bad_variant() {
    let input: DeriveInput = parse_quote! {
        enum OrderError {
            #[error(NotFound, "a", status = 200)]
            A,
            #[error(Nowhere, "b")]
            B,
            #[r#source]
            #[error(Unavailable, "offline")]
            Offline { cause: StoreError },
            #[error(Internal, "write failed")]
            Write(#[from(false)] std::io::Error),
            #[error("missing", NotFound)]
            Missing,
            #[error(NotFound, "c", status = 600)]
            C,
        }
    };

    let Err(error) = expand(&input) else {
        panic!("expected compile errors")
    };

    let messages: Vec<_> = error.into_iter().map(|e| e.to_string()).collect();
    assert_eq!(messages.len(), 6, "{messages:#?}");
    assert!(messages[0].contains("between 400 and 599"), "{messages:#?}");
    assert!(messages[1].contains("unknown kind"), "{messages:#?}");
    assert!(
        messages[2].contains("put `#[source]` on the field"),
        "{messages:#?}"
    );
    assert!(
        messages[3].contains("`#[from]` takes no arguments"),
        "{messages:#?}"
    );
    assert!(messages[4].contains("put the kind first"), "{messages:#?}");
    assert!(messages[5].contains("between 400 and 599"), "{messages:#?}");
}
