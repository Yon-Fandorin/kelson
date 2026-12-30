//! The languages that the terminal of the process asks for.

use std::env;

// Returns the language tags or locales that the user asked for, most preferred first.
pub fn requested() -> Vec<String> {
    preferences(
        |name| env::var_os(name).map(|value| value.to_string_lossy().into_owned()),
        system_languages,
    )
}

// Reads the locale variables through `variable`, and asks `system` when none of them is set.
fn preferences(
    variable: impl Fn(&str) -> Option<String>,
    system: impl FnOnce() -> Vec<String>,
) -> Vec<String> {
    let value_of = |name: &str| variable(name).filter(|value| !value.is_empty());
    let Some(locale) = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(value_of)
    else {
        return system();
    };

    // The `C` and `POSIX` locales ask for no translation, whatever `LANGUAGE` says.
    if matches!(locale.split(['.', '@']).next(), Some("C" | "POSIX")) {
        return Vec::new();
    }

    // GNU gettext reads the `LANGUAGE` list before the locale itself, and stops at a `C` in it.
    value_of("LANGUAGE")
        .unwrap_or_default()
        .split(':')
        .chain([locale.as_str()])
        .take_while(|name| !matches!(*name, "C" | "POSIX"))
        .map(str::to_owned)
        .collect()
}

// Returns the preferred UI languages of the Windows user.
#[cfg(windows)]
fn system_languages() -> Vec<String> {
    sys_locale::get_locales().collect()
}

// Returns nothing, because elsewhere the locale variables carry the user's languages.
#[cfg(not(windows))]
fn system_languages() -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests;
