//! Tests the language list and options accepted by `texts!`.

use proc_macro2::TokenStream;
use quote::quote;

use super::Input;

// Returns why the arguments of a call are refused.
fn refused(args: TokenStream) -> String {
    syn::parse2::<Input>(args)
        .err()
        .expect("arguments that are refused")
        .to_string()
}

#[test]
fn tags_are_written_as_the_crate_writes_them() {
    assert_eq!(
        refused(quote!(k; "locales", ["en", "pt_br"])),
        "write `pt_br` as `pt-BR`"
    );
    assert_eq!(
        refused(quote!(k; "locales", ["zh-hant"])),
        "write `zh-hant` as `zh-Hant`"
    );
    assert_eq!(
        refused(quote!(k; "locales", ["ca-Valencia"])),
        "write `ca-Valencia` as `ca-valencia`"
    );
    assert!(refused(quote!(k; "locales", ["english!"])).contains("is not a language tag"));
    assert_eq!(
        refused(quote!(k; "locales", ["en", "en"])),
        "`en` is listed twice"
    );
    assert_eq!(
        refused(quote!(k; "locales", ["en"], partial = ["en"])),
        "`en` is listed twice"
    );
    assert!(refused(quote!(k; "locales", [])).contains("at least one complete language"));
    assert!(
        refused(quote!(k; "locales", [], partial = ["en"]))
            .contains("a partial language cannot be the default")
    );
    assert!(refused(quote!(k; "/locales", ["en"])).contains("relative to Cargo.toml"));
    assert!(refused(quote!(k; "", ["en"])).contains("relative to Cargo.toml"));
}

#[test]
fn options_after_the_languages_are_known_and_written_once() {
    assert_eq!(
        refused(quote!(k; "locales", ["en"], same_values, same_values)),
        "`same_values` is written twice"
    );
    assert_eq!(
        refused(quote!(k; "locales", ["en"], partial = ["ko"], same_values, partial = ["ja"])),
        "`partial` is written twice"
    );
    assert_eq!(
        refused(quote!(k; "locales", ["en"], fixed, same_values, fixed)),
        "`fixed` is written twice"
    );
    assert_eq!(
        refused(quote!(k; "locales", ["en"], optional = ["ko"])),
        "expected `partial = [..]`, `same_values` or `fixed`"
    );
}

#[test]
fn options_come_in_any_order() {
    for args in [
        quote!(k; "locales", ["en"], partial = ["ko"], same_values, fixed),
        quote!(k; "locales", ["en"], fixed, partial = ["ko"], same_values),
        quote!(k; "locales", ["en"], same_values, fixed, partial = ["ko"],),
    ] {
        let input = syn::parse2::<Input>(args).expect("arguments that parse");

        assert!(input.same_values && input.fixed);
        assert_eq!(input.languages.len(), 2);
    }
}
