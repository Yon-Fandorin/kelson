use syn::parse_quote;

use super::support::{error, expand};

#[test]
fn rejects_conflicting_field_options_even_across_attributes() {
    for options in [
        quote::quote!(#[error(skip, violations)]),
        quote::quote!(#[error(retry_after)] #[error(skip)]),
        quote::quote!(#[error(violations, retry_after)]),
    ] {
        let message = error(parse_quote! {
            enum OrderError {
                #[error(InvalidArgument, "bad order")]
                Invalid { #options data: Data }
            }
        });

        assert!(message.contains("choose only one"), "{message}");
    }
}

#[test]
fn rejects_from_with_additional_fields() {
    let expected = "`#[from]` requires a single field. For additional fields, use `#[source]` and \
                    construct the error in a `map_err` closure.";

    let struct_message = error(parse_quote! {
        #[error(Internal, "read failed", code = "io.read")]
        struct ReadError {
            #[from]
            cause: std::io::Error,
            path: String,
        }
    });

    assert_eq!(struct_message, expected);

    let enum_message = error(parse_quote! {
        #[error(helpers = false)]
        enum FileError {
            #[error(Internal, "read failed")]
            Read(#[from] std::io::Error, String),
        }
    });

    assert_eq!(enum_message, expected);
}

#[test]
fn rejects_multiple_source_fields() {
    let message = error(parse_quote! {
        #[error(Internal, "read failed", code = "io.read")]
        struct ReadError {
            source: A,
            #[source]
            cause: B,
        }
    });

    assert_eq!(message, "only one field can be the source");
}

#[test]
fn rejects_repeated_field_options_across_fields() {
    for option in [quote::quote!(violations), quote::quote!(retry_after)] {
        let message = error(parse_quote! {
            #[error(Internal, "read failed", code = "io.read")]
            struct ReadError {
                #[error(#option)]
                a: A,
                #[error(#option)]
                b: B,
            }
        });

        assert_eq!(
            message,
            "mark at most one field each as `violations` or `retry_after`"
        );
    }
}

#[test]
fn accepts_violations_and_retry_after_on_different_fields() {
    let input = parse_quote! {
        #[error(Internal, "read failed", code = "io.read")]
        struct ReadError {
            #[error(violations)]
            a: A,
            #[error(retry_after)]
            b: B,
        }
    };

    expand(&input).unwrap();
}

#[test]
fn only_the_standard_spellings_of_option_are_optional() {
    for (written, converted) in [
        (quote::quote!(Option<Inner>), quote::quote!(Inner)),
        (quote::quote!((Option<Inner>)), quote::quote!(Inner)),
        (
            quote::quote!(std::option::Option<Inner>),
            quote::quote!(Inner),
        ),
        (
            quote::quote!(::core::option::Option<Inner>),
            quote::quote!(Inner),
        ),
        (
            quote::quote!(::Option<Inner>),
            quote::quote!(::Option<Inner>),
        ),
        (
            quote::quote!(other::Option<Inner>),
            quote::quote!(other::Option<Inner>),
        ),
        (quote::quote!(MaybeInner), quote::quote!(MaybeInner)),
    ] {
        let generated = expand(&parse_quote! {
            enum OuterError {
                #[error(Internal, "failed")]
                Failed(#[from] #written),
            }
        })
        .unwrap()
        .to_string();
        let conversion =
            quote::quote!(::core::convert::From<#converted> for OuterError).to_string();
        assert!(generated.contains(&conversion), "{written}: {generated}");
    }
}
