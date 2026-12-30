//! Checks configuration and startup errors before subscriber installation.

use kelson_telemetry::{Config, Error, check_level, init};
use tracing::{dispatcher, subscriber::set_global_default};
use tracing_subscriber::Registry;

#[test]
fn writer_setup_reports_the_io_error_only_through_its_source() {
    use std::{error::Error as _, io};

    let error = Error::StderrSetup {
        source: io::Error::other("thread limit reached"),
    };
    let source = error.source().unwrap().downcast_ref::<io::Error>().unwrap();
    assert_eq!(source.to_string(), "thread limit reached");
    assert!(!error.to_string().contains(&source.to_string()));
}

#[test]
fn check_level_takes_the_filters_that_init_takes() {
    check_level("warn,shop=info,shop::db=debug").unwrap();

    let error = check_level("debug,shop").unwrap_err();
    assert!(
        matches!(error, Error::InvalidLevel { directive: 2 }),
        "{error:?}"
    );
}

#[test]
fn invalid_directives_leave_the_global_slot_available() {
    for level in [
        "",
        " ",
        "verbose",
        "1",
        "info,",
        "warn,,debug",
        "=info",
        "shop=",
        "shop=bogus",
        "a=b=c",
        "shop[request]=trace",
        "shop name=info",
        "debug,shop=secret-marker",
    ] {
        let config = Config::default().level(level);
        assert!(!format!("{config:?}").contains("secret-marker"));

        let error = init(config).unwrap_err();
        assert!(matches!(error, Error::InvalidLevel { .. }), "{level}");
        assert!(!error.to_string().contains("secret-marker"));
    }

    set_global_default(Registry::default()).unwrap();
    assert!(matches!(
        init(Config::default()),
        Err(Error::AlreadyInitialized)
    ));
    dispatcher::get_default(|current| assert!(current.is::<Registry>()));
}
