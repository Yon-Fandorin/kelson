use syn::{DeriveInput, parse_quote};

use super::support::error;

#[test]
fn rejects_the_reserved_kelson_prefix() {
    for input in [
        parse_quote!(
            #[error(Internal, "broken", code = "kelson.internal")]
            struct Broken;
        ),
        parse_quote! {
            #[error(prefix = "kelson")]
            enum AppError {
                #[error(Internal, "broken")]
                Broken,
            }
        },
        parse_quote! {
            enum KelsonError {
                #[error(Internal, "broken")]
                Broken,
            }
        },
    ] {
        assert_eq!(error(input), "the `kelson.` prefix is reserved for kelson");
    }
}

#[test]
fn rejects_missing_and_malformed_explicit_codes() {
    let message = error(parse_quote! {
        #[error(NotFound, "missing")]
        struct Missing;
    });

    assert!(
        message.starts_with("a struct error needs `code"),
        "{message}"
    );

    for code in ["order not found", "order..missing"] {
        let message = error(parse_quote! {
            #[error(NotFound, "missing", code = #code)]
            struct Missing;
        });

        assert!(
            message.starts_with("a code contains"),
            "{code:?}: {message}"
        );
    }
}

#[test]
fn rejects_codes_built_from_unusable_names() {
    let message = error(parse_quote! {
        enum OrderError {
            #[error(NotFound, "missing")]
            Über,
        }
    });

    assert!(
        message.starts_with("the code built from the names, `order.Über`, is not valid"),
        "{message}"
    );
}

#[test]
fn rejects_a_code_constant_hidden_by_another_variant() {
    let message = error(parse_quote! {
        enum ServiceError {
            #[error(Internal, "database unavailable")]
            DB,
            #[error(transparent)]
            DB_CODE(Inner),
        }
    });

    assert!(
        message.contains("code constant `DB_CODE` conflicts with a variant"),
        "{message}"
    );
}

#[test]
fn rejects_repeated_codes_and_code_constants() {
    let input: DeriveInput = parse_quote! {
        enum OrderError {
            #[error(NotFound, "a", code = "order.same")] A,
            #[error(NotFound, "b", code = "order.same")] B,
        }
    };

    let message = error(input);
    assert!(
        message.contains("code `order.same` is already used"),
        "{message}"
    );

    let constants: DeriveInput = parse_quote! {
        enum NetError {
            #[error(NotFound, "a", code = "net.a")] HTTPServer,
            #[error(NotFound, "b", code = "net.b")] HttpServer,
        }
    };

    let message = error(constants);
    assert!(message.contains("code constant `HTTP_SERVER`"), "{message}");
}
