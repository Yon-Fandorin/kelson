//! Compares what `texts!` read with the codes of the program.

use std::{collections::BTreeMap, fmt};

use kelson_i18n::{
    __private::{Source, Sources, stand_ins},
    Language, Languages,
};

use crate::{
    Code, CodeInfo, Kind, registered_codes, render::built_in_message, status::valid_status,
};

/// Generates a test of the error translations of a [`texts!`](kelson_i18n) module, which checks
/// its keys and variables against the codes linked into the test binary.
///
/// Give it the `all()` of the module, at module scope. Link each library that defines errors,
/// for example with `use my_app as _;`. Run `cargo test -- --show-output` for coverage.
///
/// ```ignore
/// mod text {
///     kelson_i18n::texts!("locales", ["en", "ko"]);
/// }
///
/// #[cfg(test)]
/// kelson_error::assert_catalog!(crate::text::all());
/// ```
///
/// Declare codes created at run time, such as validator rules, with an extra list.
///
/// ```ignore
/// #[cfg(test)]
/// use kelson_error::{CodeInfo, Kind};
///
/// #[cfg(test)]
/// kelson_error::assert_catalog!(crate::text::all(), [
///     CodeInfo::new("validation.range", Kind::InvalidArgument, "out of range")
///         .with_arg_names(&["min", "max"]),
/// ]);
/// ```
///
/// Translations may be missing, unless you [require them](#requiring-translations). The test fails
/// for:
///
/// - A key of `errors.ftl` that is no key of a public code, of a kind (`kelson-kind-*`) or of an
///   HTTP status (`kelson-status-*`). Internal errors use only the message of their kind.
/// - A variable, also in `.help` and in messages it refers to, that is not a public argument of the
///   error. A message of a kind or status takes none.
/// - The key of an error in another file, where it translates nothing.
/// - Two codes with one translation key, and a code with the key of a kind or status.
///
/// What `texts!` checks of every message, such as the plural categories of each language, fails
/// the build instead. The test reports how many public codes each language has a message for,
/// counting kelson's own, which a language such as `ko-KR` takes from `ko`.
///
/// # Requiring translations
///
/// With `complete`, after the list of codes if there is one, the test also fails for a public code
/// that a language has no message for:
///
/// ```ignore
/// #[cfg(test)]
/// kelson_error::assert_catalog!(crate::text::all(), complete);
/// ```
///
/// Each language of the list then needs a message in its `errors.ftl` for every public code, also
/// for those of kelson, and the failure names that file and each key that it lacks. As for the
/// texts of `texts!`, a parent in the list does not stand in for a complete language. No message
/// is needed:
///
/// - In a language listed in `partial`, for which its parents and the default language stand in.
/// - In a default language that is English, such as `en`: kelson takes the message of `#[error]` to
///   be its text.
/// - For a code of kelson in `en`, `ko` or a language under them, such as `ko-KR`, where kelson has
///   the message.
/// - For an internal error, or for `.help`, whose text in the error then shows.
/// - For a kind or HTTP status (`kelson-kind-*`, `kelson-status-*`). In a language that is neither
///   English nor Korean, internal errors and response titles can still show in another language.
///
/// A default that is not English translates every code, or the English of `#[error]` would show in
/// it. `en` then translates every code too, or the default would show in place of that English.
///
/// The public codes are those of every error type that is linked into the test, also of other
/// crates and of types for tests only, and one `texts!` module has to translate them all. Leave
/// `complete` out if your translations are spread over several modules.
///
/// Cargo does not notice a new `errors.ftl` by itself, so add the `build.rs` that `texts!`
/// describes.
#[macro_export]
macro_rules! assert_catalog {
    (@test $texts:expr, $extra:expr, $complete:literal) => {
        #[test]
        fn kelson_catalog() -> ::core::result::Result<(), $crate::testkit::CatalogProblems> {
            let coverage = $crate::testkit::check_catalog($texts, &$extra, $complete)
                .map_err($crate::testkit::CatalogProblems)?;
            ::std::println!("{coverage}");

            ::core::result::Result::Ok(())
        }
    };
    ($texts:expr $(,)?) => {
        $crate::assert_catalog!(@test $texts, [], false);
    };
    // This arm comes first because the next arm would take `complete` for a list of codes.
    ($texts:expr, complete $(,)?) => {
        $crate::assert_catalog!(@test $texts, [], true);
    };
    ($texts:expr, $extra:expr $(,)?) => {
        $crate::assert_catalog!(@test $texts, $extra, false);
    };
    ($texts:expr, $extra:expr, complete $(,)?) => {
        $crate::assert_catalog!(@test $texts, $extra, true);
    };
}

// The problems that fail the test of `assert_catalog!`.
#[doc(hidden)]
pub struct CatalogProblems(pub String);

// A test shows the error that it returns with `Debug`, which would write a `String` on one line.
impl fmt::Debug for CatalogProblems {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "\n{}", self.0)
    }
}

// Checks translations for `assert_catalog!` and returns coverage by language or one problem
// per line. With `complete`, a missing required translation is also a problem.
#[doc(hidden)]
pub fn check_catalog<S: Sources + ?Sized>(
    texts: &S,
    extra: &[CodeInfo],
    complete: bool,
) -> Result<String, String> {
    let codes = codes_by_key(registered_codes().iter().chain(extra))?;

    let mut problems = Vec::new();
    let mut reports = Vec::new();
    // The default language comes first.
    for (index, source) in texts.sources().iter().enumerate() {
        check_language(source, &codes, &mut problems);

        let lineage = with_parents(source.tag);
        let missing: Vec<&str> = codes
            .keys()
            .map(String::as_str)
            .filter(|key| !translated(source, lineage, key))
            .collect();
        reports.push(format!(
            "{}: {}/{} public codes translated",
            source.tag,
            codes.len() - missing.len(),
            codes.len()
        ));

        // kelson takes the message of `#[error]` to be English, so an English default has it.
        let default = index == 0;
        let english = lineage.iter().any(|language| language.as_str() == "en");
        if complete && !source.partial && !(default && english) && !missing.is_empty() {
            problems.push(untranslated(source, default, &missing));
        }
    }

    if problems.is_empty() {
        Ok(reports.join("\n"))
    } else {
        Err(problems.join("\n"))
    }
}

// Returns the codes that have messages of their own, by translation key. An internal error shows
// the message of its kind only.
fn codes_by_key<'a>(
    codes: impl Iterator<Item = &'a CodeInfo>,
) -> Result<BTreeMap<String, CodeInfo>, String> {
    let mut by_key = BTreeMap::new();
    for info in codes {
        if info.kind == Kind::Internal {
            continue;
        }

        let key = Code::new(info.code).message_key();
        if common_key(&key) {
            return Err(format!(
                "code `{}` uses reserved translation key `{key}`",
                info.code
            ));
        }

        if let Some(first) = by_key.insert(key.clone(), *info) {
            return Err(format!(
                "translation key `{key}` is shared by codes `{}` and `{}`",
                first.code, info.code
            ));
        }
    }

    Ok(by_key)
}

fn check_language(source: &Source, codes: &BTreeMap<String, CodeInfo>, problems: &mut Vec<String>) {
    for &(key, place) in source.texts {
        if codes.contains_key(key) || common_key(key) {
            problems.push(format!(
                "{place}: `{key}` translates an error, which a text does not; move it to \
                 `errors.ftl`"
            ));
        }
    }

    let mut unknown = None;
    for error in source.errors {
        let (key, place) = (error.key, error.place);
        let arguments = if common_key(key) {
            &[]
        } else if let Some(info) = codes.get(key) {
            info.arg_names
        } else {
            // Report an unknown key only once for both its value and its help.
            if unknown.replace(key) != Some(key) {
                problems.push(format!(
                    "{place}: `{key}` is not the key of a public code, so it is never shown; \
                     correct it, or list a code that is made at run time in `assert_catalog!`"
                ));
            }

            continue;
        };

        for variable in error.variables {
            if !arguments.contains(variable) {
                let shown = error
                    .attribute
                    .map_or_else(|| key.to_owned(), |attribute| format!("{key}.{attribute}"));
                problems.push(format!(
                    "{place}: `{shown}` uses `${variable}`, which is not a public argument of the \
                     error"
                ));
            }
        }
    }
}

// Returns whether `key` is the message of a kind or of an HTTP status.
fn common_key(key: &str) -> bool {
    if let Some(kind) = key.strip_prefix("kelson-kind-") {
        return Kind::ALL.iter().any(|entry| entry.as_str() == kind);
    }

    key.strip_prefix("kelson-status-")
        .is_some_and(|status| status.len() == 3 && status.parse::<u16>().is_ok_and(valid_status))
}

// Returns the language `tag` and its parents, such as `ko-KR` and `ko`, whose messages of kelson
// a request in `tag` is shown.
fn with_parents(tag: &str) -> &'static [Language] {
    // The one language of a list is its default, so no other language stands in for it.
    Languages::new([tag])
        .map(|languages| stand_ins(languages.default_language()))
        // `texts!` has checked the tag.
        .unwrap_or_default()
}

// Returns whether `key` has a message in the `errors.ftl` of `source`, or among those of kelson
// in `lineage`, the language of `source` and its parents.
fn translated(source: &Source, lineage: &[Language], key: &str) -> bool {
    let own = source
        .errors
        .iter()
        .any(|error| error.key == key && error.attribute.is_none());

    own || lineage
        .iter()
        .any(|language| built_in_message(language.as_str(), key).is_some())
}

// Returns the problem of a language that lacks the translations of `missing`.
fn untranslated(source: &Source, default: bool, missing: &[&str]) -> String {
    let (tag, file) = (source.tag, source.errors_file);
    let keys: Vec<String> = missing.iter().map(|key| format!("`{key}`")).collect();
    // The default language cannot be partial.
    let or_partial = if default {
        String::new()
    } else {
        format!(", or list `{tag}` in `partial`")
    };

    let new_file = if source.errors.is_empty() {
        "; Cargo notices a new file only with the `build.rs` that `texts!` describes"
    } else {
        ""
    };

    format!(
        "{file}: `{tag}` has no translation of {}; add `<key> = ..` there for \
         each{or_partial}{new_file}",
        keys.join(", ")
    )
}
