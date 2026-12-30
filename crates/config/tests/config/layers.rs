//! Files, profiles and layers: what a load reads, which value wins and which input fails it.

use std::fs;

use kelson_config::{Config, serde::Deserialize, validator::Validate};
use tempfile::TempDir;

use crate::{
    fixtures::{MAX_ORDERS_VARIABLE, Shop},
    support::{MARKER, assert_redacted, isolated},
};

#[test]
fn each_layer_replaces_only_the_keys_it_sets() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("kelson.dev.toml"), "shop.max_orders = 3").unwrap();

    // A later default replaces an earlier one, so 9 never shows.
    let config = isolated(&dir)
        .default_value("shop.max_orders", 9)
        .default_value("shop.max_orders", 1)
        .default_value("shop.label", "kept");
    let assert_winner = |config: &Config, expected: u16| {
        let settings = config.load().unwrap();
        let shop = settings.section::<Shop>("shop").unwrap();
        assert_eq!(shop.value.max_orders, expected);
        assert_eq!(
            shop.value.label.as_deref(),
            Some("kept"),
            "layer {expected}"
        );
        assert!(shop.warnings.is_empty(), "layer {expected}");
    };

    assert_winner(&config, 1);
    fs::write(dir.path().join("kelson.toml"), "[shop]\nmax_orders = 2").unwrap();
    assert_winner(&config, 2);
    let config = config.profile("dev");
    assert_winner(&config, 3);
    let config = config.environment([(MAX_ORDERS_VARIABLE, "4")]);
    assert_winner(&config, 4);
    let config = config.override_value("shop.max_orders", 5);
    assert_winner(&config, 5);
    let config = config.override_option("shop.max_orders", None::<u16>);
    assert_winner(&config, 5);
    assert_winner(&config.override_option("shop.max_orders", Some(6)), 6);
}

#[test]
fn explicit_profile_wins_and_missing_files_can_be_retried() {
    let dir = TempDir::new().unwrap();
    let config = isolated(&dir).environment([("KELSON_PROFILE", "absent")]);
    let error = config.load().unwrap_err();
    assert!(error.origin.ends_with("kelson.absent.toml"));
    assert_eq!(error.reason, "file not found");

    let config = config.profile("Test-1_local");
    let path = dir.path().join("kelson.Test-1_local.toml");
    fs::write(&path, "shop.max_orders = 12").unwrap();
    let original = config.load().unwrap();

    fs::write(path, "shop.max_orders = 30").unwrap();
    let updated = config.load().unwrap();
    assert_eq!(
        original.section::<Shop>("shop").unwrap().value.max_orders,
        12
    );
    assert_eq!(
        updated.section::<Shop>("shop").unwrap().value.max_orders,
        30
    );
}

#[test]
fn the_last_environment_choice_controls_settings_profiles_and_references() {
    let dir = TempDir::new().unwrap();
    let config = Config::new()
        .directory(dir.path())
        .default_value("shop.max_orders", 1)
        .default_value("shop.label", "${LABEL:-base}")
        .environment([
            ("KELSON_PROFILE", "absent"),
            (MAX_ORDERS_VARIABLE, "2"),
            ("LABEL", "old"),
        ])
        .without_environment();

    let shop = config
        .load()
        .unwrap()
        .section::<Shop>("shop")
        .unwrap()
        .value;
    assert_eq!(shop.max_orders, 1);
    assert_eq!(shop.label.as_deref(), Some("base"));

    let config = config.environment([(MAX_ORDERS_VARIABLE, "3"), ("LABEL", "new")]);
    let shop = config
        .load()
        .unwrap()
        .section::<Shop>("shop")
        .unwrap()
        .value;
    assert_eq!(shop.max_orders, 3);
    assert_eq!(shop.label.as_deref(), Some("new"));
}

#[test]
fn without_files_skips_both_files_regardless_of_builder_order() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("kelson.toml"), "shop.max_orders = 2").unwrap();
    fs::write(dir.path().join("kelson.dev.toml"), "shop.max_orders = 3").unwrap();

    for (case, config) in [
        isolated(&dir).profile("dev").without_files(),
        isolated(&dir).profile("absent").without_files(),
        Config::new()
            .without_files()
            .without_files()
            .directory(dir.path())
            .profile("../invalid")
            .without_environment(),
    ]
    .into_iter()
    .enumerate()
    {
        let config = config
            .default_value("shop.max_orders", 1)
            .override_value("shop.label", "child");
        let shop = config
            .load()
            .unwrap()
            .section::<Shop>("shop")
            .unwrap()
            .value;
        assert_eq!(shop.max_orders, 1, "builder {case}");
        assert_eq!(shop.label.as_deref(), Some("child"), "builder {case}");
    }
}

#[test]
fn without_files_keeps_environment_values_and_substitutions_on_reload() {
    let config = Config::new()
        .without_files()
        .environment([
            ("KELSON_PROFILE", "../invalid"),
            (MAX_ORDERS_VARIABLE, "4"),
            (MAX_ORDERS_VARIABLE, "5"),
        ])
        .override_value("shop.label", "${KELSON_PROFILE}");
    for _ in 0..2 {
        let shop = config
            .load()
            .unwrap()
            .section::<Shop>("shop")
            .unwrap()
            .value;
        assert_eq!(shop.max_orders, 5);
        assert_eq!(shop.label.as_deref(), Some("../invalid"));
    }

    let error = config.without_environment().load().unwrap_err();
    assert_eq!(error.origin, "overrides");
    assert_eq!(error.key, "shop.label");
    assert_eq!(error.reason, "missing environment variable");
}

#[test]
fn files_come_only_from_the_given_directory() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("kelson.toml"), "shop.max_orders = 2").unwrap();

    // The child directory does not exist, which counts as a missing base file.
    let settings = isolated(&dir)
        .directory(dir.path().join("absent"))
        .default_value("shop.max_orders", 1)
        .load()
        .unwrap();
    assert_eq!(
        settings.section::<Shop>("shop").unwrap().value.max_orders,
        1
    );
}

#[test]
fn an_unreadable_base_file_fails_the_load() {
    let dir = TempDir::new().unwrap();
    // A directory cannot be read as a file, whichever user runs the test.
    let path = dir.path().join("kelson.toml");
    fs::create_dir(&path).unwrap();

    let error = isolated(&dir).load().unwrap_err();
    assert_eq!(error.origin, path.display().to_string());
    assert_eq!(error.key, "");
    // The reason depends on how the platform reports reading a directory.
    assert!(
        matches!(error.reason, "cannot read file" | "permission denied"),
        "{}",
        error.reason
    );
}

#[test]
fn later_files_replace_earlier_arrays_in_full() {
    #[derive(Deserialize, Validate)]
    struct Allow {
        ports: Vec<u16>,
    }

    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("kelson.toml"), "allow.ports = [2, 3]").unwrap();
    fs::write(dir.path().join("kelson.dev.toml"), "allow.ports = [4]").unwrap();
    let config = isolated(&dir).default_value("allow.ports", [1]);
    let ports = |config: &Config| {
        let settings = config.load().unwrap();

        settings.section::<Allow>("allow").unwrap().value.ports
    };

    assert_eq!(ports(&config), [2, 3]);
    assert_eq!(ports(&config.profile("dev")), [4]);
}

#[test]
fn a_none_input_replaces_an_earlier_value() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("kelson.toml"), "shop.label = 'west'").unwrap();

    let over_a_file = isolated(&dir)
        .default_value("shop.max_orders", 1)
        .override_value("shop.label", None::<String>);
    let over_a_default = isolated(&dir)
        .without_files()
        .default_value("shop.max_orders", 1)
        .default_value("shop.label", "east")
        .default_value("shop.label", None::<String>);

    for config in [over_a_file, over_a_default] {
        let settings = config.load().unwrap();
        assert_eq!(settings.section::<Shop>("shop").unwrap().value.label, None);
    }
}

#[test]
fn overrides_cannot_repair_invalid_toml_in_either_file() {
    for file in ["kelson.toml", "kelson.dev.toml"] {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(file);
        fs::write(&path, "shop.max_orders = [").unwrap();
        let config = isolated(&dir)
            .profile("dev")
            .override_value("shop.max_orders", 5);
        let error = config.load().unwrap_err();
        assert_eq!(error.origin, path.display().to_string());
        assert_eq!(error.reason, "invalid TOML");
        config.without_files().load().unwrap();
    }
}

#[test]
fn malformed_input_fails_before_extraction() {
    let dir = TempDir::new().unwrap();

    for name in ["", "../prod", "a.b", "a\\b", "prod:stream"] {
        let Err(error) = isolated(&dir).profile(name).load() else {
            panic!("profile {name:?} was accepted");
        };

        assert_eq!(error.origin, "overrides");
        assert_eq!(error.key, "profile");
        assert_eq!(error.reason, "invalid profile name");
    }

    for name in ["", "../prod"] {
        let Err(error) = isolated(&dir)
            .environment([("KELSON_PROFILE", name)])
            .load()
        else {
            panic!("KELSON_PROFILE {name:?} was accepted");
        };

        assert_eq!(error.origin, "KELSON_PROFILE");
        assert_eq!(error.key, "profile");
        assert_eq!(error.reason, "invalid profile name");
    }

    for (key, reason) in [
        ("KELSON__", "invalid key path"),
        ("KELSON__SHOP__", "invalid key path"),
        ("KELSON__SHOP.NAME", "invalid environment key"),
        ("KELSON__shop", "invalid environment key"),
    ] {
        let Err(error) = isolated(&dir).environment([(key, MARKER)]).load() else {
            panic!("{key} was accepted");
        };

        assert_eq!(error.origin, key);
        assert_eq!(error.reason, reason, "{key}");
        assert_redacted(&error);
    }

    let path = dir.path().join("kelson.toml");
    fs::write(&path, format!("shop.label = '{MARKER}")).unwrap();
    let error = isolated(&dir).load().unwrap_err();
    assert_eq!(error.origin, path.display().to_string());
    assert_eq!(error.reason, "invalid TOML");
    assert_redacted(&error);

    fs::write(path, [0xff]).unwrap();
    assert_eq!(isolated(&dir).load().unwrap_err().reason, "expected UTF-8");
}
