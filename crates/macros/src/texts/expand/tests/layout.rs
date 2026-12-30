//! Where the files are.

use quote::quote;

use super::support::{Package, arguments};

#[test]
fn the_directory_holds_a_folder_for_each_language() {
    let errors = Package::new(&[]).errors();

    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].starts_with("cannot read `locales`: "),
        "{errors:?}"
    );
    assert!(errors[0].ends_with("such as `locales/en/`"), "{errors:?}");
}

#[test]
fn every_listed_language_has_a_folder_with_a_file() {
    let missing = "there is no `locales/ko` folder; create it with a `.ftl` file, or remove \"ko\" \
                   from the list";
    let package = Package::new(&[("locales/en/app.ftl", "a = A\n")]);
    assert_eq!(package.errors()[0], missing);

    let file = Package::new(&[("locales/en/app.ftl", "a = A\n"), ("locales/ko", "")]);
    assert_eq!(
        file.errors_with(quote!(::kelson_i18n; "locales", ["en"], partial = ["ko"])),
        [missing]
    );

    let package = Package::new(&[
        ("locales/en/app.ftl", "a = A\n"),
        ("locales/ko/notes.txt", "a = 가\n"),
    ]);
    assert_eq!(
        package.errors()[0],
        "`locales/ko` has no `.ftl` file; add one"
    );
}

#[test]
fn a_folder_that_no_language_reads_is_refused() {
    let package = Package::new(&[
        ("locales/en/app.ftl", "a = A\n"),
        ("locales/ko/app.ftl", "a = 가\n"),
        ("locales/ja/app.ftl", "a = あ\n"),
    ]);

    assert_eq!(
        package.errors(),
        [
            "`locales/ja` is not in the language list; add \"ja\" or move the folder out of `locales`"
        ]
    );
}

#[test]
fn a_folder_that_names_no_language_is_moved() {
    // `shared` has the shape of a tag, but no language code is that long.
    for name in ["templates", "shared", "old.bak"] {
        let path = format!("locales/{name}/app.ftl");
        let package = Package::new(&[
            ("locales/en/app.ftl", "a = A\n"),
            ("locales/ko/app.ftl", "a = 가\n"),
            (&path, "a = A\n"),
        ]);

        assert_eq!(
            package.errors(),
            [format!(
                "`locales/{name}` is not a language folder; move it out of `locales`"
            )]
        );
    }
}

// A file that is not read would be found only where a text is missing.
#[test]
fn translations_that_are_not_read_are_refused() {
    let package = Package::new(&[
        ("locales/en/app.ftl", "a = A\n"),
        ("locales/en/Extra.FTL", "b = B\n"),
        ("locales/en/pages/home.ftl", "c = C\n"),
        ("locales/en/pages/deep/cart.ftl", "d = D\n"),
        ("locales/en/images/logo.svg", "<svg/>"),
        ("locales/ko/app.ftl", "a = 가\n"),
        ("locales/Shared.Ftl", "e = E\n"),
    ]);

    assert_eq!(
        package.errors(),
        [
            "`locales/Shared.Ftl` is outside a language folder; move it to \
             `locales/en/Shared.ftl`",
            "`locales/en/Extra.FTL` is not read; rename it to `locales/en/Extra.ftl`",
            "`locales/en/pages/deep/cart.ftl` is not read; move it into `locales/en`",
            "`locales/en/pages/home.ftl` is not read; move it into `locales/en`",
        ]
    );
}

#[test]
fn a_folder_under_another_spelling_is_renamed() {
    let package = Package::new(&[
        ("locales/en/app.ftl", "a = A\n"),
        ("locales/pt_BR/app.ftl", "a = A\n"),
    ]);

    let errors = package.errors_with(quote!(::kelson_i18n; "locales", ["en", "pt-BR"]));

    assert_eq!(errors, ["rename `locales/pt_BR` to `pt-BR`"]);
}

#[test]
fn a_translation_file_belongs_to_a_language() {
    let package = Package::new(&[
        ("locales/en/app.ftl", "a = A\n"),
        ("locales/ko/app.ftl", "a = 가\n"),
        ("locales/shared.ftl", "b = B\n"),
        ("locales/README.md", "Notes."),
    ]);

    assert_eq!(
        package.errors(),
        ["`locales/shared.ftl` is outside a language folder; move it to `locales/en/shared.ftl`"]
    );
}

#[test]
fn hidden_files_are_not_read() {
    let package = Package::new(&[
        ("locales/en/app.ftl", "a = A\n"),
        ("locales/en/.#app.ftl", "not a translation"),
        ("locales/ko/app.ftl", "a = 가\n"),
    ]);

    let analysis = package.analyze(arguments());

    assert!(analysis.errors.is_none());
    assert_eq!(analysis.languages[0].files.len(), 1);
}

#[test]
fn files_are_embedded_in_order_with_slashes() {
    let package = Package::new(&[
        ("res/i18n/en/b.ftl", "b = B\n"),
        ("res/i18n/en/a.ftl", "a = A\n"),
    ]);

    let analysis = package.analyze(quote!(::kelson_i18n; "res/i18n/", ["en"]));

    assert!(analysis.errors.is_none());
    assert_eq!(
        analysis.languages[0].files,
        ["res/i18n/en/a.ftl", "res/i18n/en/b.ftl"]
    );
}

#[test]
fn a_mistake_names_the_file_and_line() {
    let package = Package::new(&[
        ("locales/en/a.ftl", "a = A\n"),
        ("locales/en/b.ftl", "\n\nb = {\n"),
        ("locales/ko/a.ftl", "a = 가\n"),
    ]);

    let errors = package.errors();

    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].starts_with("locales/en/b.ftl:3: "), "{errors:?}");
}

// Cargo rebuilds when a file changes only if the code includes it, which the compiled texts do
// not do by themselves.
#[test]
fn every_file_that_is_read_is_included() {
    let package = Package::new(&[
        ("locales/en/a.ftl", "a = A\n"),
        (
            "locales/en/b.ftl",
            "b = { NUMBER($x, useGrouping: \"true\") ->\n   *[other] B\n }\n",
        ),
    ]);

    let code = package.code(quote!(::kelson_i18n; "locales", ["en"]));

    assert_eq!(code.matches("include_str").count(), 2, "{code}");
    for path in ["\"/locales/en/a.ftl\"", "\"/locales/en/b.ftl\""] {
        assert!(code.contains(path), "{code}");
    }
}
