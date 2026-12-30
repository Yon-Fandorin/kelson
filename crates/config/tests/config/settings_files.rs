//! The methods that put something else in place of `kelson.toml`: a file at a path, text or
//! settings from the application, or nothing.

use std::fs;

use kelson_config::{Config, Diagnostic, FileFormat, serde::Deserialize, validator::Validate};
use serde_json::json;
use tempfile::TempDir;

use crate::{
    fixtures::{MAX_ORDERS_VARIABLE, Shop},
    support::{MARKER, assert_redacted, isolated},
};

fn shop(config: &Config) -> Result<Shop, Diagnostic> {
    Ok(config.load()?.section::<Shop>("shop")?.value)
}

fn max_orders(config: &Config) -> Result<u16, Diagnostic> {
    Ok(shop(config)?.max_orders)
}

// Returns a directory whose `kelson.toml` sets `shop.max_orders` to 9, so that a test notices
// if a load still reads it.
#[expect(clippy::unwrap_used, reason = "a helper that only the tests call")]
fn directory() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("kelson.toml"), "shop.max_orders = 9").unwrap();

    dir
}

#[test]
fn a_file_at_a_path_replaces_kelson_toml() {
    let dir = directory();
    let path = dir.path().join("app.toml");
    fs::write(&path, "shop.max_orders = 2").unwrap();

    assert_eq!(max_orders(&isolated(&dir).file(&path)).unwrap(), 2);
    assert_eq!(max_orders(&isolated(&dir).optional_file(&path)).unwrap(), 2);
}

#[test]
fn only_an_optional_file_may_be_missing() {
    let dir = directory();
    let path = dir.path().join("app.toml");

    let error = isolated(&dir).file(&path).load().unwrap_err();
    assert_eq!(error.origin, path.display().to_string());
    assert_eq!(error.reason, "file not found");
    assert_eq!(error.line, None);

    let config = isolated(&dir)
        .default_value("shop.max_orders", 7)
        .optional_file(&path);
    assert_eq!(max_orders(&config).unwrap(), 7);
}

#[cfg(unix)]
#[test]
fn an_optional_file_without_read_permission_is_denied() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("app.toml");
    fs::write(&path, "shop.max_orders = 2").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    // The superuser reads the file whatever its mode says, so there is nothing to check.
    if fs::File::open(&path).is_ok() {
        return;
    }

    let error = isolated(&dir).optional_file(&path).load().unwrap_err();
    assert_eq!(error.origin, path.display().to_string());
    assert_eq!(error.reason, "permission denied");
}

#[test]
fn a_relative_path_starts_at_the_settings_directory() {
    #[derive(Deserialize, Validate)]
    struct Package {
        name: String,
    }

    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("Cargo.toml"), "package.name = 'other'").unwrap();
    let name = |config: Config| {
        let settings = config.load().unwrap();

        settings.section::<Package>("package").unwrap().value.name
    };

    assert_eq!(name(isolated(&dir).file("Cargo.toml")), "other");
    assert_eq!(name(isolated(&dir).optional_file("Cargo.toml")), "other");

    // Without `directory` it is the current one. Cargo runs an integration test in its package
    // directory.
    let config = Config::new().without_environment();
    assert_eq!(name(config.file("Cargo.toml")), "kelson-config");
}

#[test]
fn a_profile_file_sits_next_to_the_file_with_the_profile_before_the_extension() {
    for (name, profile_name) in [
        ("app.toml", "app.dev.toml"),
        ("app", "app.dev"),
        ("app.local.toml", "app.local.dev.toml"),
    ] {
        // Each name has its own directory, so that no other profile file can stand in.
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, "shop.max_orders = 1\nshop.label = 'base'").unwrap();
        fs::write(dir.path().join(profile_name), "shop.max_orders = 2").unwrap();
        let config = isolated(&dir).file(&path).profile("dev");

        let shop = shop(&config).unwrap();
        assert_eq!(shop.max_orders, 2, "{name}");
        assert_eq!(shop.label.as_deref(), Some("base"), "{name}");
    }
}

#[test]
fn a_selected_profile_needs_its_file_next_to_an_optional_one() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("kelson.test.toml"), "").unwrap();
    let path = dir.path().join("app.toml");

    let error = isolated(&dir)
        .environment([("KELSON_PROFILE", "test")])
        .optional_file(&path)
        .load()
        .unwrap_err();
    let profile = dir.path().join("app.test.toml");
    assert_eq!(error.origin, profile.display().to_string());
    assert_eq!(error.reason, "file not found");
}

#[test]
fn relative_file_references_start_at_the_folder_of_the_named_file() {
    let dir = TempDir::new().unwrap();
    let folder = dir.path().join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(dir.path().join("secret"), "in the directory").unwrap();
    fs::write(folder.join("secret"), "in the folder").unwrap();
    let path = folder.join("app.toml");
    fs::write(&path, "shop.label = '${file:secret}'").unwrap();
    let text = "shop.label = '${file:secret}'";
    let base = || isolated(&dir).default_value("shop.max_orders", 1);
    let label = |config: Config| shop(&config).unwrap().label.unwrap();

    assert_eq!(label(base().file(&path)), "in the folder");
    assert_eq!(label(base().optional_file(&path)), "in the folder");
    assert_eq!(label(base().file_text(&path, text)), "in the folder");

    // A relative path starts at the settings directory, and so does its folder.
    let relative = "folder/app.toml";
    assert_eq!(label(base().file(relative)), "in the folder");
    assert_eq!(label(base().file_text(relative, text)), "in the folder");

    // Every layer follows the file, also one that is missing.
    for config in [base().file(&path), base().optional_file("folder/none.toml")] {
        let config = config.override_value("shop.label", "${file:secret}");
        assert_eq!(label(config), "in the folder");
    }

    // Settings without a file keep the directory.
    let settings = json!({ "shop": { "label": "${file:secret}" } });
    let config = base().parsed_file(path.display().to_string(), settings);
    assert_eq!(label(config), "in the directory");
}

#[test]
fn text_that_the_application_read_stands_for_the_files() {
    let dir = directory();
    let path = dir.path().join("app.toml");
    let config = isolated(&dir)
        .default_value("shop.label", "default")
        .profile("dev")
        .file_text(&path, "shop.max_orders = 2");

    // Neither the path nor a profile file exists, and none is read.
    let shop = shop(&config).unwrap();
    assert_eq!(shop.max_orders, 2);
    assert_eq!(shop.label.as_deref(), Some("default"));

    let config = config.environment([(MAX_ORDERS_VARIABLE, "3")]);
    assert_eq!(max_orders(&config).unwrap(), 3);

    let config = isolated(&dir).file_text(&path, "shop.max_orders = ");
    let error = config.load().unwrap_err();
    assert_eq!(error.origin, path.display().to_string());
    assert_eq!(error.reason, "invalid TOML");

    // The builder keeps the text until the load, and its debug output does not show it.
    let config = isolated(&dir).file_text(&path, MARKER);
    assert!(!format!("{config:?}").contains(MARKER));
}

#[test]
fn a_named_format_wins_over_the_extension() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("app.yaml");
    let text = "shop.max_orders = 2";
    fs::write(&path, text).unwrap();
    fs::write(dir.path().join("app.dev.yaml"), "shop.label = 'profile'").unwrap();

    for config in [
        isolated(&dir).file(&path).profile("dev"),
        isolated(&dir).optional_file(&path).profile("dev"),
    ] {
        let shop = shop(&config.format(FileFormat::Toml)).unwrap();
        assert_eq!(shop.max_orders, 2);
        assert_eq!(shop.label.as_deref(), Some("profile"));
    }

    let config = isolated(&dir)
        .file_text(&path, text)
        .format(FileFormat::Toml);
    assert_eq!(max_orders(&config).unwrap(), 2);
}

// None of these files is YAML, so a load that read one as YAML would fail.
#[test]
fn a_named_format_applies_only_to_a_file_that_the_application_chose() {
    let dir = directory();
    let base = || isolated(&dir).format(FileFormat::Yaml);
    assert_eq!(max_orders(&base()).unwrap(), 9);

    fs::write(dir.path().join("kelson.dev.toml"), "shop.max_orders = 8").unwrap();
    assert_eq!(max_orders(&base().profile("dev")).unwrap(), 8);

    fs::write(dir.path().join("orders.toml"), "shop.max_orders = 7").unwrap();
    assert_eq!(max_orders(&base().name("orders")).unwrap(), 7);

    let parsed = json!({ "shop": { "max_orders": 6 } });
    let config = base().parsed_file("config", parsed);
    assert_eq!(max_orders(&config).unwrap(), 6);

    let config = base().without_files().default_value("shop.max_orders", 5);
    assert_eq!(max_orders(&config).unwrap(), 5);
}

#[cfg(not(feature = "yaml"))]
#[test]
fn yaml_needs_the_yaml_feature() {
    let dir = directory();
    let path = dir.path().join("app.yaml");
    let config = isolated(&dir)
        .default_value("shop.max_orders", 7)
        .optional_file(&path);
    assert_eq!(max_orders(&config).unwrap(), 7);

    fs::write(&path, "shop: {max_orders: 2}").unwrap();
    let bare = dir.path().join("app");
    fs::write(&bare, "shop: {max_orders: 2}").unwrap();
    let yaml = || isolated(&dir).format(FileFormat::Yaml);
    for (config, origin) in [
        (isolated(&dir).file(&path), &path),
        (isolated(&dir).file_text(&path, ""), &path),
        (yaml().file(&bare), &bare),
        (yaml().file_text(&bare, ""), &bare),
    ] {
        let error = config.load().unwrap_err();
        assert_eq!(error.origin, origin.display().to_string());
        assert_eq!(
            error.reason,
            "reading YAML needs the yaml feature of kelson-config"
        );
    }
}

#[cfg(not(feature = "json"))]
#[test]
fn json_needs_the_json_feature() {
    let dir = directory();
    let json = isolated(&dir).format(FileFormat::Json);
    for config in [
        isolated(&dir).file_text("app.json", "{}"),
        json.file_text("app", "{}"),
    ] {
        let error = config.load().unwrap_err();
        assert_eq!(
            error.reason,
            "reading JSON needs the json feature of kelson-config"
        );
    }
}

#[test]
fn settings_that_the_application_parsed_stand_for_the_files() {
    let dir = directory();
    let config = isolated(&dir)
        .default_value("shop.label", "default")
        .profile("dev")
        .parsed_file("config.yaml", json!({ "shop": { "max_orders": 2 } }));

    let loaded = shop(&config).unwrap();
    assert_eq!(loaded.max_orders, 2);
    assert_eq!(loaded.label.as_deref(), Some("default"));

    let config = config.environment([(MAX_ORDERS_VARIABLE, "3")]);
    assert_eq!(max_orders(&config).unwrap(), 3);

    let settings = json!({ "shop": { "max_orders": MARKER } });
    let error = max_orders(&isolated(&dir).parsed_file("config.yaml", settings)).unwrap_err();
    assert_eq!(error.origin, "config.yaml");
    assert_eq!(error.key, "shop.max_orders");
    assert_eq!(error.reason, "wrong type");
    assert_eq!(error.line, None);
    assert_redacted(&error);
}

#[test]
fn the_last_choice_of_a_settings_file_wins() {
    let dir = directory();
    let path = dir.path().join("app.toml");
    fs::write(&path, "shop.max_orders = 2").unwrap();
    let text = "shop.max_orders = 3";
    let parsed = || json!({ "shop": { "max_orders": 4 } });
    let base = || isolated(&dir).default_value("shop.max_orders", 1);

    for (expected, config) in [
        (2, base().without_files().file(&path)),
        (1, base().file(&path).without_files()),
        (3, base().without_files().file_text("app.toml", text)),
        (4, base().without_files().parsed_file("config", parsed())),
        (2, base().file_text("app.toml", text).file(&path)),
        (3, base().file(&path).file_text("app.toml", text)),
        (4, base().file(&path).parsed_file("config", parsed())),
        (
            1,
            base()
                .parsed_file("config", parsed())
                .optional_file(dir.path().join("none")),
        ),
    ] {
        assert_eq!(max_orders(&config).unwrap(), expected);
    }
}
