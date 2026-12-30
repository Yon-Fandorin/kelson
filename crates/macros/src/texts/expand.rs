//! Reads the files of one `texts!` call, checks them and generates its code.

use std::{env, path::Path};

use proc_macro2::{Span, TokenStream};

use super::{
    check::{self, Usage},
    compare, compile,
    emit::{self, Language},
    input::Input,
    problems::Problems,
    source,
    translation::{self, Translation},
    variants::{self, Variant},
};

pub fn expand(args: TokenStream) -> TokenStream {
    let input = match syn::parse2::<Input>(args) {
        Ok(input) => input,
        Err(error) => return error.into_compile_error(),
    };

    let Some(manifest) = env::var_os("CARGO_MANIFEST_DIR") else {
        let message = "`texts!` needs `CARGO_MANIFEST_DIR`, which Cargo sets";

        return syn::Error::new(Span::call_site(), message).into_compile_error();
    };

    let analysis = analyze(&input, Path::new(&manifest));
    let code = emit::emit(&input, &analysis.variants, &analysis.languages);
    let errors = analysis.errors.map(syn::Error::into_compile_error);

    quote::quote!(#errors #code)
}

// What the files of one `texts!` call hold.
struct Analysis {
    // The variants of the enum. A mistake in one place does not remove the others, so it does
    // not hide behind an error at each use.
    variants: Vec<Variant>,
    // What to embed of each language.
    languages: Vec<Language>,
    errors: Option<syn::Error>,
}

fn analyze(input: &Input, manifest: &Path) -> Analysis {
    let mut problems = Problems::new(input.directory.span());
    let files = source::read(manifest, input, &mut problems);
    let resources: Vec<Vec<_>> = files
        .iter()
        .map(|files| {
            files
                .iter()
                .map(|file| translation::parse(file, &mut problems))
                .collect()
        })
        .collect();
    // With a syntax error, whole entries are missing, so comparing languages would only repeat it.
    let complete = problems.is_empty();

    let translations: Vec<Translation<'_>> = input
        .languages
        .iter()
        .zip(&files)
        .zip(&resources)
        .map(|((listed, files), resources)| {
            Translation::index(listed, files, resources, &mut problems)
        })
        .collect();
    let usages: Vec<Usage<'_>> = translations
        .iter()
        .map(|translation| check::translation(translation, &mut problems))
        .collect();

    if complete {
        compare::languages(&translations, &usages, input.same_values, &mut problems);
    }

    let variants = variants::merge(&translations, &usages, &mut problems);
    let languages = compile::languages(input, &translations, &usages, &variants, &mut problems);

    Analysis {
        variants,
        languages,
        errors: problems.finish(),
    }
}

#[cfg(test)]
mod tests;
