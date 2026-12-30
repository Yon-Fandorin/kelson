//! Parses the arguments of `texts!` and checks the list of languages.

use std::path::Path;

use syn::{
    Ident, LitStr, Path as SynPath, Token, bracketed,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
};

use super::tag::usual_spelling;

// `$crate; "locales", ["en", "ko"], partial = ["ja"], same_values, fixed`.
pub struct Input {
    // Path to `kelson_i18n` as the calling `texts!` names it.
    pub krate: SynPath,
    pub directory: LitStr,
    // The complete languages in the listed order, with the default first, then the partial ones.
    pub languages: Vec<Listed>,
    // Whether a translation must use every value that the default language uses.
    pub same_values: bool,
    // Whether the module has `Fixed`.
    pub fixed: bool,
}

pub struct Listed {
    pub tag: LitStr,
    // Whether texts may be missing from it.
    pub partial: bool,
}

impl Parse for Input {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let krate = input.parse()?;
        input.parse::<Token![;]>()?;

        let directory: LitStr = input.parse()?;
        check_directory(&directory)?;
        input.parse::<Token![,]>()?;
        let mut languages: Vec<Listed> = tags(input)?
            .into_iter()
            .map(|tag| Listed {
                tag,
                partial: false,
            })
            .collect();
        if languages.is_empty() {
            let message = "list at least one complete language, such as [\"en\"]; a partial \
                           language cannot be the default";

            return Err(syn::Error::new(directory.span(), message));
        }

        let mut partial = None;
        let mut same_values = false;
        let mut fixed = false;
        // The options come in any order, and a comma may follow the last one.
        while input.parse::<Option<Token![,]>>()?.is_some() && !input.is_empty() {
            let name: Ident = input.parse()?;
            match name.to_string().as_str() {
                "partial" if partial.is_none() => {
                    input.parse::<Token![=]>()?;
                    partial = Some(tags(input)?);
                },
                "same_values" if !same_values => same_values = true,
                "fixed" if !fixed => fixed = true,
                written @ ("partial" | "same_values" | "fixed") => {
                    let message = format!("`{written}` is written twice");

                    return Err(syn::Error::new(name.span(), message));
                },
                _ => {
                    let message = "expected `partial = [..]`, `same_values` or `fixed`";

                    return Err(syn::Error::new(name.span(), message));
                },
            }
        }

        languages.extend(
            partial
                .into_iter()
                .flatten()
                .map(|tag| Listed { tag, partial: true }),
        );
        check_tags(&languages)?;

        Ok(Self {
            krate,
            directory,
            languages,
            same_values,
            fixed,
        })
    }
}

// Parses `["en", "ko"]`.
fn tags(input: ParseStream<'_>) -> syn::Result<Punctuated<LitStr, Token![,]>> {
    let list;
    bracketed!(list in input);

    Punctuated::parse_terminated(&list)
}

fn check_directory(directory: &LitStr) -> syn::Result<()> {
    let value = directory.value();
    if value.is_empty() || Path::new(&value).has_root() {
        let message = "give the translation directory relative to Cargo.toml, such as \"locales\"";

        return Err(syn::Error::new(directory.span(), message));
    }

    Ok(())
}

fn check_tags(languages: &[Listed]) -> syn::Result<()> {
    for (index, listed) in languages.iter().enumerate() {
        let tag = listed.tag.value();
        let Some(usual) = usual_spelling(&tag) else {
            let message = format!("`{tag}` is not a language tag, such as \"en\" or \"zh-Hant\"");

            return Err(syn::Error::new(listed.tag.span(), message));
        };

        if tag != usual {
            let message = format!("write `{tag}` as `{usual}`");

            return Err(syn::Error::new(listed.tag.span(), message));
        }

        if languages[..index]
            .iter()
            .any(|before| before.tag.value() == tag)
        {
            let message = format!("`{tag}` is listed twice");

            return Err(syn::Error::new(listed.tag.span(), message));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests;
