//! Configuration inputs, built-in and registered sections, unknown-key warnings and the log
//! format.

use std::fs;

#[cfg(feature = "http")]
use kelson::http::axum::Router;
use kelson::{
    App, RunError, StartupError,
    config::{Config, serde::Deserialize, validator::Validate},
    telemetry,
};
use tokio::time;

use crate::{
    fixtures::{Shop, SlowShop, warnings},
    probe::{LIMIT, Probe},
};

// Unknown keys in the built-in sections.
const UNKNOWN_BUILT_IN_KEYS: [&str; 3] = ["app.typo", "telemetry.typo", "lifecycle.typo"];

#[test]
fn child_can_skip_working_directory_files_and_keep_process_variables() {
    Probe::start("inputs").finish(0);
}

#[test]
fn configure_applies_builders_immediately_and_can_replace_built_ins() {
    Probe::start("configure").finish(0);
}

#[test]
fn rejects_reserved_and_duplicate_sections_before_installing() {
    Probe::start("registration").finish(0);
}

#[test]
fn unknown_keys_in_built_in_sections_are_reported_and_logged() {
    let mut probe = Probe::start("warnings");
    probe.finish(0);

    let log = probe.stderr();
    for key in UNKNOWN_BUILT_IN_KEYS {
        assert!(
            log.lines()
                .any(|line| line.contains("WARN") && line.contains(key)),
            "no warning for {key}: {log}"
        );
    }
}

#[test]
fn logs_default_to_pretty_info_and_can_be_json() {
    let mut pretty = Probe::start("log");
    pretty.finish(0);
    let log = pretty.stderr();
    assert!(log.contains("info event"), "{log}");
    assert!(!log.contains("debug event"), "{log}");
    assert!(!log.lines().any(|line| line.starts_with('{')), "{log}");

    let mut json = Probe::start_with("log", |command| {
        command.env("KELSON__TELEMETRY__FORMAT", "json");
    });
    json.finish(0);
    let log = json.stderr();
    assert!(log.contains("info event"), "{log}");
    assert!(
        log.lines()
            .all(|line| line.starts_with('{') && line.ends_with('}')),
        "{log}"
    );
}

pub async fn check_inputs() {
    fs::write("kelson.toml", "telemetry.level = [").unwrap();
    let result = App::new("child")
        .configure(|config| {
            config
                .without_environment()
                .override_value("telemetry.level", "warn")
        })
        .run()
        .await;
    let Err(RunError::Startup(StartupError::Config(error))) = result else {
        panic!("expected a configuration error: {result:?}");
    };
    assert_eq!(error.origin, "kelson.toml");
    assert_eq!(error.reason, "invalid TOML");

    App::new("child")
        .configure(Config::without_files)
        .config_section::<Shop>("shop")
        .run_with(|cx| async move {
            assert_eq!(cx.name(), "orders");
            assert_eq!(cx.config::<Shop>().unwrap().orders, 42);
            assert_eq!(
                warnings(&cx),
                [("unknown", "unknown section"), ("shop.typo", "unknown key")]
            );

            Ok(())
        })
        .await
        .unwrap();
}

pub async fn check_configure() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use kelson::config::validator::ValidationErrors;

    static VALIDATIONS: AtomicUsize = AtomicUsize::new(0);

    #[derive(Deserialize)]
    struct Listener {
        port: u16,
    }

    impl Validate for Listener {
        fn validate(&self) -> Result<(), ValidationErrors> {
            VALIDATIONS.fetch_add(1, Ordering::Relaxed);

            Ok(())
        }
    }

    let result = App::new("child")
        .configure(|config| config.override_value("app.name", "discarded"))
        .configure(|_| Config::new().without_files().without_environment())
        .run()
        .await;
    let Err(RunError::Startup(StartupError::Config(error))) = result else {
        panic!("expected missing built-ins: {result:?}");
    };
    assert_eq!(error.key, "app");
    assert_eq!(error.reason, "missing section");

    let mut calls = Vec::new();
    let app = App::new("child")
        .configure(|config| {
            calls.push("first");
            config
                .without_files()
                .without_environment()
                .override_value("listen.port", "invalid")
        })
        .config_section::<Listener>("listen")
        .configure(|config| {
            calls.push("second");
            config.override_value("listen.port", 8080)
        });
    assert_eq!(calls, ["first", "second"]);
    assert_eq!(VALIDATIONS.load(Ordering::Relaxed), 0);

    app.run_with(|cx| async move {
        assert_eq!(cx.name(), "child");
        assert_eq!(cx.config::<Listener>().unwrap().port, 8080);
        assert!(cx.warnings().is_empty());

        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(VALIDATIONS.load(Ordering::Relaxed), 1);
}

pub async fn check_registration() {
    fs::write("kelson.toml", "invalid = [").unwrap();
    for (app, rejected) in [
        (App::new("shop").config_section::<Shop>("app"), "app"),
        (
            App::new("shop").config_section::<Shop>("telemetry"),
            "telemetry",
        ),
        (
            App::new("shop").config_section::<Shop>("lifecycle"),
            "lifecycle",
        ),
        (App::new("shop").config_section::<Shop>(" "), " "),
        (
            App::new("shop")
                .config_section::<Shop>("shop")
                .config_section::<SlowShop>("shop"),
            "shop",
        ),
        (
            App::new("shop")
                .config_section::<Shop>("shop")
                .config_section::<Shop>("store"),
            "store",
        ),
    ] {
        let result = time::timeout(LIMIT, app.run()).await.unwrap();
        assert!(
            matches!(
                &result,
                Err(RunError::Startup(StartupError::Registration(name))) if name == rejected
            ),
            "{rejected:?}: {result:?}"
        );
    }

    #[cfg(feature = "http")]
    {
        let result = App::new("shop")
            .configure(Config::without_files)
            .config_section::<Shop>("listen")
            .http(Router::new())
            .run()
            .await;
        assert!(
            matches!(
                &result,
                Err(RunError::Startup(StartupError::Registration(name))) if name == "listen"
            ),
            "{result:?}"
        );
    }

    telemetry::init(telemetry::Config::default()).unwrap();
}

// Reports unknown keys in every built-in section.
pub async fn check_warnings() {
    App::new("shop")
        .configure(|config| {
            UNKNOWN_BUILT_IN_KEYS.into_iter().fold(
                config.without_files().without_environment(),
                |config, key| config.override_value(key, "ignored"),
            )
        })
        .run_with(|cx| async move {
            assert_eq!(
                warnings(&cx),
                UNKNOWN_BUILT_IN_KEYS.map(|key| (key, "unknown key"))
            );

            Ok(())
        })
        .await
        .unwrap();
}

// Logs one event at the default level and one below it.
pub async fn log_events() {
    App::new("shop")
        .run_with(|_| async {
            tracing::debug!("debug event");
            tracing::info!("info event");

            Ok(())
        })
        .await
        .unwrap();
}
