use quote::quote;
use syn::parse_quote;

use super::expand;

#[test]
fn rejects_attribute_arguments() {
    let item = parse_quote!(impl CodedError for Failure {});
    let error = expand(quote!(extra), &item).unwrap_err();
    assert!(error.to_string().contains("takes no arguments"), "{error}");
}

#[test]
fn accepts_coded_error_paths() {
    for path in [
        quote!(CodedError),
        quote!(kelson_error::CodedError),
        quote!(r#CodedError),
        quote!(kelson_error::r#CodedError),
        quote!(errors::CodedError),
    ] {
        let item = parse_quote!(impl #path for Failure {});
        let result = expand(quote!(), &item);
        assert!(result.is_ok(), "failed to expand `{path}`: {result:?}");
    }
}

#[test]
fn requires_a_coded_error_impl() {
    for item in [
        parse_quote!(impl Coded for Failure {}),
        parse_quote!(impl Default for Failure {}),
        parse_quote!(impl Failure {}),
    ] {
        let error = expand(quote!(), &item).unwrap_err();
        assert!(error.to_string().contains("impl CodedError for"), "{error}");
    }
}

#[test]
fn points_generic_impls_to_explicit_conversion() {
    for trait_name in [quote!(CodedError), quote!(r#CodedError)] {
        let item = parse_quote!(
            impl<T> #trait_name for Failure<T> {}
        );
        let error = expand(quote!(), &item).unwrap_err().to_string();
        assert!(error.contains("cannot register a generic impl"), "{error}");
        assert!(error.contains("Error::from_coded"), "{error}");
    }
}
