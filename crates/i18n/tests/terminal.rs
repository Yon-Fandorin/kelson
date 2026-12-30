//! `Languages::for_terminal` reads the environment of the running process.

use std::{env, process::Command};

use kelson_i18n::Languages;

// Names the language that a child process expects `for_terminal` to choose.
const EXPECTED: &str = "KELSON_I18N_EXPECTED";

// Runs `test` again in a child process whose only locale variables are `variables`, because
// changing the variables of this process would race with other tests.
#[expect(clippy::unwrap_used, reason = "a helper that only the tests call")]
fn run_child(test: &str, variables: &[(&str, &str)], expected: &str) {
    let mut command = Command::new(env::current_exe().unwrap());
    command.args(["--exact", test]);
    for name in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
        command.env_remove(name);
    }

    let output = command
        .envs(variables.iter().copied())
        .env(EXPECTED, expected)
        .output()
        .unwrap();

    let report = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{variables:?}: {report}");
    // A name that matches no test would also exit successfully.
    assert!(report.contains("1 passed"), "{variables:?}: {report}");
}

#[test]
fn for_terminal_reads_the_locale_variables() {
    if let Ok(expected) = env::var(EXPECTED) {
        let languages = Languages::new(["en", "ko", "ja"]).unwrap();
        assert_eq!(languages.for_terminal().as_str(), expected);

        return;
    }

    run_child(
        "for_terminal_reads_the_locale_variables",
        &[("LANG", "ko_KR"), ("LANGUAGE", "ja:en")],
        "ja",
    );
}

#[cfg(not(windows))]
#[test]
fn for_terminal_takes_the_default_without_a_locale_variable() {
    if let Ok(expected) = env::var(EXPECTED) {
        let languages = Languages::new(["en", "ko"]).unwrap();
        assert_eq!(languages.for_terminal().as_str(), expected);

        return;
    }

    run_child(
        "for_terminal_takes_the_default_without_a_locale_variable",
        &[("LANGUAGE", "ko")],
        "en",
    );
}

#[cfg(windows)]
#[test]
fn for_terminal_asks_windows_without_a_locale_variable() {
    if env::var_os(EXPECTED).is_some() {
        // Asking for the last listed language checks that the whole list is read.
        let system = sys_locale::get_locales().last().unwrap();
        // The default is one that Windows does not list, so another choice came from Windows.
        let languages = Languages::new(["eo", &system]).unwrap();
        assert_eq!(Some(languages.for_terminal()), languages.find(&system));

        return;
    }

    run_child(
        "for_terminal_asks_windows_without_a_locale_variable",
        &[],
        "the system language",
    );
}
