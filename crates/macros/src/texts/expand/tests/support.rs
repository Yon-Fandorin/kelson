//! A package with translation files and what `texts!` reports of it.

use std::fs;

use proc_macro2::TokenStream;
use quote::quote;
use tempfile::TempDir;

use super::super::{Analysis, analyze};
use crate::texts::{emit, input::Input};

// A package with translation files.
pub struct Package(TempDir);

impl Package {
    pub fn new(files: &[(&str, &str)]) -> Self {
        let root = tempfile::tempdir().expect("a temporary directory");
        for (path, text) in files {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().expect("a folder")).expect("a new folder");
            fs::write(path, text).expect("a new file");
        }

        Self(root)
    }

    // Returns a package with one file for English and one for Korean.
    pub fn pair(english: &str, korean: &str) -> Self {
        Self::new(&[
            ("locales/en/app.ftl", english),
            ("locales/ko/app.ftl", korean),
        ])
    }

    pub fn analyze(&self, args: TokenStream) -> Analysis {
        let input: Input = syn::parse2(args).expect("arguments that parse");

        analyze(&input, self.0.path())
    }

    // Returns the code that a call with `args` expands to.
    pub fn code(&self, args: TokenStream) -> String {
        let input: Input = syn::parse2(args).expect("arguments that parse");
        let analysis = analyze(&input, self.0.path());

        emit::emit(&input, &analysis.variants, &analysis.languages).to_string()
    }

    // Returns what a call with `args` reports.
    pub fn errors_with(&self, args: TokenStream) -> Vec<String> {
        self.analyze(args)
            .errors
            .into_iter()
            .flatten()
            .map(|error| error.to_string())
            .collect()
    }

    // Returns what a call with English and Korean reports.
    pub fn errors(&self) -> Vec<String> {
        self.errors_with(arguments())
    }
}

pub fn arguments() -> TokenStream {
    quote!(::kelson_i18n; "locales", ["en", "ko"])
}

// Returns the one mistake that the files have.
pub fn only_error(english: &str, korean: &str) -> String {
    let errors = Package::pair(english, korean).errors();
    assert_eq!(errors.len(), 1, "{errors:?}");

    errors.concat()
}

pub fn assert_accepted(english: &str, korean: &str) {
    let errors = Package::pair(english, korean).errors();
    assert!(errors.is_empty(), "{errors:?}");
}

// Returns what a package of the one language `tag` reports for `text`.
pub fn errors(tag: &str, text: &str) -> Vec<String> {
    let path = format!("locales/{tag}/app.ftl");

    Package::new(&[(&path, text)]).errors_with(quote!(::kelson_i18n; "locales", [#tag]))
}

// Returns a message that chooses by `keys`, with `*[other]` last.
pub fn select(keys: &[&str]) -> String {
    let branches: String = keys.iter().map(|key| format!("    [{key}] 1\n")).collect();

    format!("a = {{ $x ->\n{branches}   *[other] 2\n }}\n")
}
