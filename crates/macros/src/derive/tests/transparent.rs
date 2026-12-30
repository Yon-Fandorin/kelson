use syn::parse_quote;

use super::support::{error, expand};

#[test]
fn rejects_transparent_with_other_options() {
    let message = error(parse_quote! {
        enum OuterError {
            #[error(transparent, help = "never shown")]
            Inner(Inner),
        }
    });

    assert_eq!(message, "`transparent` takes no other options");
}

#[test]
fn rejects_source_marker_on_transparent_fields() {
    let message = error(parse_quote! {
        enum OuterError {
            #[error(transparent)]
            Inner(#[source] Inner),
        }
    });

    assert_eq!(
        message,
        "remove `#[source]` because `transparent` forwards the inner error's source"
    );
}

#[test]
fn rejects_transparent_structs() {
    let message = error(parse_quote! {
        #[error(transparent)]
        struct OuterError(Inner);
    });

    assert_eq!(message, "`transparent` is for enum variants");
}

#[test]
fn rejects_transparent_unit_variants() {
    let message = error(parse_quote! {
        enum OuterError {
            #[error(transparent)]
            Empty,
        }
    });

    assert_eq!(message, "`transparent` needs exactly one field");
}

#[test]
fn rejects_transparent_variants_with_two_fields() {
    let message = error(parse_quote! {
        enum OuterError {
            #[error(transparent)]
            Inner(Inner, String),
        }
    });

    assert_eq!(message, "`transparent` needs exactly one field");
}

#[test]
fn rejects_transparent_fields_marked_skip() {
    let message = error(parse_quote! {
        enum OuterError {
            #[error(transparent)]
            Inner(#[error(skip)] Inner),
        }
    });

    assert_eq!(message, "a `transparent` field takes no field options");
}

#[test]
fn rejects_transparent_optional_fields() {
    let message = error(parse_quote! {
        enum OuterError {
            #[error(transparent)]
            Inner(#[from] Option<Inner>),
        }
    });

    assert_eq!(
        message,
        "`transparent` takes its text and code from the inner error, and an `Option` has neither \
         when it is `None`. Give the variant a kind and a message, and mark the field `#[source]` \
         or `#[from]`"
    );
}

#[test]
fn accepts_transparent_fields_marked_from() {
    let input = parse_quote! {
        enum OuterError {
            #[error(transparent)]
            Inner(#[from] Inner),
        }
    };

    expand(&input).unwrap();
}
