//! `RUST_LOG`: where it ranks among the inputs of `telemetry.level` and what an app does with a
//! value that it cannot use.

use std::{ffi::OsStr, fs};
#[cfg(unix)]
use std::{ffi::OsString, os::unix::ffi::OsStringExt};

use kelson::App;

use crate::probe::Probe;

#[test]
fn rust_log_outranks_the_files() {
    let log = stderr_of(
        "log",
        "telemetry.level = 'error'",
        &[("RUST_LOG", "debug".as_ref())],
    );

    assert!(log.contains("debug event"), "{log}");
    assert!(!log.contains("RUST_LOG"), "{log}");
}

#[test]
fn rust_log_outranks_a_default_of_the_app() {
    let log = stderr_of("log-default", "", &[("RUST_LOG", "debug".as_ref())]);

    assert!(log.contains("debug event"), "{log}");
}

#[test]
fn the_settings_variable_and_overrides_outrank_rust_log() {
    let file = "telemetry.level = 'error'";
    let debug = ("RUST_LOG", OsStr::new("debug"));
    for (case, variables) in [
        (
            "log",
            &[debug, ("KELSON__TELEMETRY__LEVEL", "info".as_ref())][..],
        ),
        ("log-override", &[debug][..]),
    ] {
        let log = stderr_of(case, file, variables);

        assert!(log.contains("info event"), "{case}: {log}");
        assert!(!log.contains("debug event"), "{case}: {log}");
    }
}

#[test]
fn a_named_app_ranks_its_own_settings_variable_above_rust_log() {
    let debug = ("RUST_LOG", OsStr::new("debug"));
    let own = [debug, ("ORDERS__TELEMETRY__LEVEL", "info".as_ref())];
    let log = stderr_of("log-named", "", &own);
    assert!(log.contains("info event"), "{log}");
    assert!(!log.contains("debug event"), "{log}");

    // The variable of the default name is unrelated to a named app.
    let other = [debug, ("KELSON__TELEMETRY__LEVEL", "info".as_ref())];
    let log = stderr_of("log-named", "", &other);
    assert!(log.contains("debug event"), "{log}");
}

#[test]
fn an_unsupported_rust_log_is_reported_under_any_filter() {
    // A target without a level is common in `RUST_LOG` and is not supported here. The log must
    // not repeat the value.
    for file in [
        "telemetry.level = 'error'",
        "telemetry.level = 'off'",
        "telemetry.level = 'shop=debug'",
    ] {
        let log = stderr_of("log", file, &[("RUST_LOG", "secret-marker".as_ref())]);

        assert!(warns(&log), "{file}: {log}");
        assert!(!log.contains("secret-marker"), "{file}: {log}");
        assert!(!log.contains("info event"), "{file}: {log}");
    }

    let log = stderr_of("log", "", &[("RUST_LOG", "secret-marker".as_ref())]);
    assert!(warns(&log), "{log}");
    assert!(!log.contains("secret-marker"), "{log}");
    assert!(log.contains("info event"), "{log}");
    assert!(!log.contains("debug event"), "{log}");
}

#[cfg(unix)]
#[test]
fn a_rust_log_that_is_not_utf8_is_reported() {
    let value = OsString::from_vec(vec![0xff]);
    let log = stderr_of("log", "", &[("RUST_LOG", &value)]);

    assert!(warns(&log), "{log}");
    assert!(log.contains("info event"), "{log}");
}

#[test]
fn an_empty_rust_log_counts_as_unset() {
    let log = stderr_of(
        "log",
        "telemetry.level = 'error'",
        &[("RUST_LOG", "".as_ref())],
    );

    assert!(!log.contains("info event"), "{log}");
    assert!(!log.contains("RUST_LOG"), "{log}");
}

#[test]
fn a_replaced_environment_supplies_rust_log_even_for_a_file_named_overrides() {
    // The process value is one that would be reported if the app read it.
    let log = stderr_of(
        "log-replaced-environment",
        "",
        &[("RUST_LOG", "shop".as_ref())],
    );

    assert!(log.contains("debug event"), "{log}");
    assert!(!log.contains("RUST_LOG"), "{log}");
}

pub async fn log_with_a_default() {
    App::new("shop")
        .configure(|config| config.default_value("telemetry.level", "error"))
        .run_with(|_| async {
            tracing::debug!("debug event");

            Ok(())
        })
        .await
        .unwrap();
}

pub async fn log_with_an_override() {
    App::new("shop")
        .configure(|config| config.override_value("telemetry.level", "info"))
        .run_with(|_| async {
            tracing::debug!("debug event");
            tracing::info!("info event");

            Ok(())
        })
        .await
        .unwrap();
}

pub async fn log_with_a_name() {
    App::new("shop")
        .configure(|config| config.name("orders"))
        .run_with(|_| async {
            tracing::debug!("debug event");
            tracing::info!("info event");

            Ok(())
        })
        .await
        .unwrap();
}

pub async fn log_with_replaced_environment() {
    App::new("shop")
        .configure(|config| {
            config
                .file_text("overrides", "telemetry.level = 'warn'")
                .environment([("RUST_LOG", "debug")])
        })
        .run_with(|_| async {
            tracing::debug!("debug event");

            Ok(())
        })
        .await
        .unwrap();
}

// Runs `case`, which logs a debug and an info event, under this `kelson.toml` and these
// variables, and returns its standard error.
fn stderr_of(case: &'static str, file: &str, variables: &[(&str, &OsStr)]) -> String {
    let mut probe = Probe::start_with(case, |command| {
        let directory = command.get_current_dir().unwrap();
        fs::write(directory.join("kelson.toml"), file).unwrap();
        command.envs(variables.iter().copied());
    });
    probe.finish(0);

    probe.stderr()
}

// Returns whether standard error warns that `RUST_LOG` is ignored and says how to write it.
fn warns(log: &str) -> bool {
    log.lines()
        .any(|line| ["WARN", "RUST_LOG", "shop=debug"].map(|part| line.contains(part)) == [true; 3])
}
