//! `Config::name`: the files and variables that a name gives and the names that a load rejects.

use std::fs;

use kelson_config::{Config, Diagnostic};
use tempfile::TempDir;

use crate::{fixtures::Shop, support::isolated};

fn max_orders(config: &Config) -> Result<u16, Diagnostic> {
    Ok(config.load()?.section::<Shop>("shop")?.value.max_orders)
}

#[test]
fn a_name_replaces_kelson_in_the_files_and_variables() {
    let dir = TempDir::new().unwrap();
    for (file, max_orders) in [
        ("orders.toml", 1),
        ("orders.dev.toml", 2),
        ("kelson.toml", 9),
        ("kelson.dev.toml", 9),
    ] {
        let text = format!("shop.max_orders = {max_orders}");
        fs::write(dir.path().join(file), text).unwrap();
    }

    let config = isolated(&dir).name("orders");
    assert_eq!(max_orders(&config).unwrap(), 1);

    let config = config.environment([("ORDERS_PROFILE", "dev"), ("KELSON_PROFILE", "none")]);
    assert_eq!(max_orders(&config).unwrap(), 2);

    let config = config.environment([
        ("ORDERS__SHOP__MAX_ORDERS", "3"),
        ("KELSON__SHOP__MAX_ORDERS", "4"),
    ]);
    assert_eq!(max_orders(&config).unwrap(), 3);
}

#[test]
fn variables_spell_a_hyphen_in_the_name_as_an_underscore() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("my-app.toml"), "shop.max_orders = 1").unwrap();
    fs::write(dir.path().join("my-app.dev.toml"), "shop.label = 'dev'").unwrap();
    let config = isolated(&dir)
        .name("my-app")
        .environment([("MY_APP_PROFILE", "dev"), ("MY_APP__SHOP__MAX_ORDERS", "2")]);

    let shop = config.load().unwrap().section::<Shop>("shop").unwrap();
    assert_eq!(shop.value.max_orders, 2);
    assert_eq!(shop.value.label.as_deref(), Some("dev"));
}

#[test]
fn a_load_rejects_a_name_that_a_file_and_a_variable_cannot_both_carry() {
    let dir = TempDir::new().unwrap();
    for name in ["", "a/b", "../orders", "orders.toml", "my app", "é"] {
        let error = isolated(&dir).name(name).load().unwrap_err();
        assert_eq!(error.origin, "overrides", "{name}");
        assert_eq!(error.key, "name", "{name}");
        assert_eq!(error.reason, "invalid application name", "{name}");
    }

    for name in ["a", "my-app", "app_2", "3d", "_x"] {
        assert!(isolated(&dir).name(name).load().is_ok(), "{name}");
    }

    // The variables need the name even where it names no file.
    let bad = || isolated(&dir).name("a/b");
    for config in [
        bad().without_files(),
        bad().file_text("app.toml", ""),
        bad().parsed_file("app", ()),
    ] {
        let error = config.load().unwrap_err();
        assert_eq!(error.reason, "invalid application name");
    }
}

#[test]
fn a_bad_profile_name_reports_the_profile_variable_of_the_name() {
    let dir = TempDir::new().unwrap();
    let error = isolated(&dir)
        .name("orders")
        .environment([("ORDERS_PROFILE", "../x")])
        .load()
        .unwrap_err();
    assert_eq!(error.origin, "ORDERS_PROFILE");
    assert_eq!(error.key, "profile");
    assert_eq!(error.reason, "invalid profile name");
}
