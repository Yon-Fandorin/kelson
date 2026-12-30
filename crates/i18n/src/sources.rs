//! The data that `kelson_error::assert_catalog!` uses to check error translations.

// What `texts!` read of one language.
#[doc(hidden)]
#[derive(Debug)]
pub struct Source {
    // The tag, such as `ko`.
    pub tag: &'static str,

    // Whether the language is listed in `partial`.
    pub partial: bool,

    // Only the default language lists messages outside `errors.ftl` with their `file:line`.
    // Every message in another language also appears in the default language.
    pub texts: &'static [(&'static str, &'static str)],

    // The messages of `errors.ftl`, sorted by key and then attribute.
    pub errors: &'static [ErrorSource],

    // The path from the package of the `errors.ftl` of the language, which need not exist.
    pub errors_file: &'static str,
}

// The value or one attribute of a message of `errors.ftl`, as it is checked.
#[doc(hidden)]
#[derive(Debug)]
pub struct ErrorSource {
    // The key of the message.
    pub key: &'static str,

    // The attribute, or `None` for the value.
    pub attribute: Option<&'static str>,

    // The variables that it shows or chooses by, also through the messages it refers to.
    pub variables: &'static [&'static str],

    // The `file:line` of the key or of the attribute.
    pub place: &'static str,
}

// The translation sources that `kelson_error::assert_catalog!` checks.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not hold what `texts!` read",
    label = "expected the `all()` of a `texts!` module"
)]
pub trait Sources {
    // Returns what was read of each language, the default first.
    fn sources(&self) -> &'static [Source];
}

// `texts!` implements this for the generated `Module`. Only `Sources` reads the data, so the
// program only includes it when it checks its translations.
#[doc(hidden)]
pub trait Checked {
    // What was read of each language, the default first.
    const SOURCES: &'static [Source];
}
