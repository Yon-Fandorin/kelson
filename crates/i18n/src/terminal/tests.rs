use super::preferences;
use crate::Languages;

// Returns the language chosen when the process has `variables` and the system lists `system`.
fn chosen(variables: &[(&str, &str)], system: &[&str]) -> String {
    let languages = Languages::new(["en", "ko", "ja"]).unwrap();
    let preferences = preferences(
        |name| {
            let found = variables.iter().find(|(variable, _)| *variable == name);

            found.map(|(_, value)| (*value).to_owned())
        },
        || system.iter().map(ToString::to_string).collect(),
    );

    languages.for_tags(preferences).to_string()
}

#[test]
fn the_first_set_variable_names_the_locale() {
    for (variables, expected) in [
        (&[("LANG", "ko_KR.UTF-8")][..], "ko"),
        (&[("LC_MESSAGES", "ko_KR"), ("LANG", "ja_JP")][..], "ko"),
        (
            &[
                ("LC_ALL", "ja_JP"),
                ("LC_MESSAGES", "ko_KR"),
                ("LANG", "ko_KR"),
            ][..],
            "ja",
        ),
        (
            &[("LC_ALL", ""), ("LC_MESSAGES", ""), ("LANG", "ko_KR.UTF-8")][..],
            "ko",
        ),
        // An unsupported locale does not pass on to the next variable or the system.
        (&[("LC_ALL", "de_DE"), ("LANG", "ko_KR")][..], "en"),
    ] {
        assert_eq!(chosen(variables, &["ko"]), expected, "{variables:?}");
    }
}

#[test]
fn the_c_and_posix_locales_give_the_default() {
    for variables in [
        &[("LC_ALL", "C"), ("LANG", "ko_KR.UTF-8")][..],
        &[("LC_ALL", "POSIX"), ("LANG", "ko_KR.UTF-8")][..],
        &[("LANG", "C.UTF-8"), ("LANGUAGE", "ko")][..],
        &[("LANG", "C"), ("LANGUAGE", "ko:ja")][..],
        &[("LANG", "POSIX@dict"), ("LANGUAGE", "ko")][..],
        &[("LANG", "ko_KR.UTF-8"), ("LANGUAGE", "C")][..],
        &[("LANG", "ko_KR.UTF-8"), ("LANGUAGE", "de:C:ja")][..],
        &[("LANG", "ko_KR.UTF-8"), ("LANGUAGE", "de:POSIX:ja")][..],
    ] {
        assert_eq!(chosen(variables, &["ko"]), "en", "{variables:?}");
    }
}

#[test]
fn the_language_list_comes_before_the_locale() {
    for (variables, expected) in [
        (&[("LANG", "ko_KR.UTF-8"), ("LANGUAGE", "ja")][..], "ja"),
        (
            &[("LANG", "ko_KR.UTF-8"), ("LANGUAGE", "ja:C:ko")][..],
            "ja",
        ),
        (
            &[("LANG", "de_DE.UTF-8"), ("LANGUAGE", "de:ko:ja")][..],
            "ko",
        ),
        // The locale serves when the list names nothing supported.
        (&[("LANG", "ko_KR.UTF-8"), ("LANGUAGE", "fr:de")][..], "ko"),
        (&[("LANG", "ko_KR.UTF-8"), ("LANGUAGE", "")][..], "ko"),
    ] {
        assert_eq!(chosen(variables, &[]), expected, "{variables:?}");
    }
}

#[test]
fn the_system_list_serves_only_when_no_variable_is_set() {
    for (variables, system, expected) in [
        (&[][..], &["fr", "ko-KR", "ja"][..], "ko"),
        (&[("LC_ALL", ""), ("LANG", "")][..], &["ja-JP"][..], "ja"),
        // `LANGUAGE` does not name a locale, and no other variable is read.
        (
            &[("LANGUAGE", "ko"), ("LC_CTYPE", "ko_KR")][..],
            &["ja"][..],
            "ja",
        ),
        (&[][..], &[][..], "en"),
    ] {
        assert_eq!(
            chosen(variables, system),
            expected,
            "{variables:?} {system:?}"
        );
    }
}
