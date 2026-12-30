use quote::ToTokens;
use syn::parse_quote;

use super::support::expand;

#[test]
fn helpers_can_be_turned_off() {
    let variant = quote::quote! {
        #[error(Internal, "read failed")]
        Read { path: String, #[source] source: std::io::Error }
    };

    let enabled = expand(&parse_quote!(enum FileError { #variant }))
        .unwrap()
        .to_string();
    assert!(enabled.contains("fn read"), "{enabled}");

    let disabled = expand(&parse_quote!(
        #[error(helpers = false)]
        enum FileError { #variant }
    ))
    .unwrap()
    .to_string();
    assert!(!disabled.contains("fn read"), "{disabled}");
}

#[test]
fn helpers_are_never_visible_outside_the_crate() {
    for (declared, expected) in [
        (quote::quote!(pub), "pub (crate)"),
        (quote::quote!(pub(crate)), "pub (crate)"),
        (quote::quote!(pub(super)), "pub (super)"),
        (
            quote::quote!(pub(in crate::storage)),
            "pub (in crate :: storage)",
        ),
        (quote::quote!(), ""),
    ] {
        let tokens = expand(&parse_quote! {
            #declared enum FileError {
                #[error(Internal, "read failed")]
                Read { path: String, #[source] source: std::io::Error }
            }
        })
        .unwrap();
        let file: syn::File = syn::parse2(tokens).unwrap();
        let helper = file
            .items
            .iter()
            .filter_map(|item| match item {
                syn::Item::Impl(implementation) if implementation.trait_.is_none() => {
                    Some(&implementation.items)
                },
                _ => None,
            })
            .flatten()
            .find_map(|item| match item {
                syn::ImplItem::Fn(function) if function.sig.ident == "read" => Some(function),
                _ => None,
            })
            .unwrap();

        assert_eq!(helper.vis.to_token_stream().to_string(), expected);
    }
}
