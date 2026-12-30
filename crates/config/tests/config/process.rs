//! Reads the process environment and rejects invalid names under the settings prefix.

use std::env;
#[cfg(unix)]
use std::os::unix::ffi::OsStringExt;
#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;
#[cfg(any(unix, windows))]
use std::{
    ffi::OsString,
    fs, io,
    path::Path,
    process::{Child, Command, ExitStatus},
    thread,
    time::{Duration, Instant},
};

use kelson_config::Config;
#[cfg(any(unix, windows))]
use tempfile::TempDir;

#[cfg(any(unix, windows))]
use crate::{
    fixtures::{MAX_ORDERS_VARIABLE, Shop},
    support::{MARKER, assert_redacted},
};

#[test]
fn environment_replaces_the_process_environment() {
    // Cargo sets this variable for the test process.
    assert!(env::var_os("CARGO_MANIFEST_DIR").is_some());
    let config = Config::new()
        .without_files()
        .environment([("OTHER", "value")])
        .override_value("shop.label", "${CARGO_MANIFEST_DIR}");
    assert_eq!(
        config.load().unwrap_err().reason,
        "missing environment variable"
    );
}

#[test]
fn without_environment_hides_process_variables_from_references() {
    // Cargo sets this variable for the test process.
    assert!(env::var_os("CARGO_MANIFEST_DIR").is_some());
    let config = Config::new()
        .without_files()
        .without_environment()
        .override_value("shop.label", "${CARGO_MANIFEST_DIR}");
    assert_eq!(
        config.load().unwrap_err().reason,
        "missing environment variable"
    );
}

#[cfg(any(unix, windows))]
#[test]
fn process_environment_rejects_invalid_names_only_under_the_settings_prefix() {
    const PROBE: &str = "KELSON_CONFIG_TEST_INVALID_NAMES";
    const PROBE_FILE: &str = ".kelson-environment-probe";
    const PROBE_LABEL: &str = "KELSON_CONFIG_TEST_LABEL";

    #[cfg(unix)]
    let suffix = OsString::from_vec(vec![0xff]);
    #[cfg(windows)]
    let suffix = OsString::from_wide(&[0xd800]);

    let mut invalid = OsString::from(MAX_ORDERS_VARIABLE);
    invalid.push(&suffix);
    let mut invalid_named = OsString::from("ORDERS__SHOP__MAX_ORDERS");
    invalid_named.push(&suffix);
    let mut unrelated = OsString::from("OTHER");
    unrelated.push(&suffix);

    // Exercise vars_os in a child without changing the parallel test runner's environment.
    if let Ok(case) = env::var(PROBE)
        && Path::new(PROBE_FILE).try_exists().unwrap()
    {
        assert!(env::var_os(&unrelated).is_some());
        let mut config = Config::new().default_value("shop.max_orders", 5);
        if case.starts_with("named") {
            config = config.name("orders");
        }

        let prefix = match case.as_str() {
            "invalid" => Some("KELSON__"),
            "named" => Some("ORDERS__"),
            _ => None,
        };

        if let Some(prefix) = prefix {
            let error = config.load().unwrap_err();
            assert_eq!(error.reason, "invalid environment key");
            assert_eq!(error.origin, prefix);
            assert_redacted(&error);
        } else {
            let shop = config.load().unwrap().section::<Shop>("shop").unwrap();
            assert_eq!(shop.value.max_orders, 5);
            // The profile file that the process variable selects holds a `${NAME}`.
            assert_eq!(shop.value.label.as_deref(), Some("from the process"));
        }

        fs::File::create_new(case).unwrap();

        return;
    }

    let dir = TempDir::new().unwrap();
    fs::File::create_new(dir.path().join(PROBE_FILE)).unwrap();
    for profile_file in ["kelson.dev.toml", "orders.dev.toml"] {
        let text = format!("shop.label = '${{{PROBE_LABEL}}}'");
        fs::write(dir.path().join(profile_file), text).unwrap();
    }

    // A named application reads its own prefix, so a `KELSON__` name is unrelated to it.
    for case in ["invalid", "named", "named-control", "control"] {
        let mut child = Command::new(env::current_exe().unwrap());
        child
            .args([
                "--exact",
                "process::process_environment_rejects_invalid_names_only_under_the_settings_prefix",
            ])
            .current_dir(dir.path())
            .env_clear()
            .env(PROBE, case)
            .env(PROBE_LABEL, "from the process")
            .env("KELSON_PROFILE", "dev")
            .env("ORDERS_PROFILE", "dev")
            .env(&unrelated, MARKER);
        if case != "control" {
            child.env(&invalid, MARKER);
        }

        if case == "named" {
            child.env(&invalid_named, MARKER);
        }

        let status = wait_for_environment_probe(child.spawn().unwrap()).unwrap();
        assert!(
            status.success(),
            "{case} environment probe failed with {status}"
        );
        assert!(dir.path().join(case).is_file());
    }
}

#[cfg(any(unix, windows))]
fn wait_for_environment_probe(mut child: Child) -> io::Result<ExitStatus> {
    // Longest wait for the probe child before it is killed.
    const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }

        if start.elapsed() > PROBE_TIMEOUT {
            let _ = child.kill();
            child.wait()?;

            return Err(io::ErrorKind::TimedOut.into());
        }

        thread::sleep(Duration::from_millis(10));
    }
}
