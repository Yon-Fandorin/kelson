use std::fs;

use kelson_config::FileFormat;
use serde_json::json;
use tempfile::TempDir;

use super::fixtures::{config, section_of};
use crate::{
    fixtures::{MAX_ORDERS_VARIABLE, Shop, Untyped},
    support::isolated,
};

#[test]
fn a_path_with_a_yaml_extension_is_yaml_and_any_other_is_toml() {
    let text = "shop:\n  max_orders: 2\n";
    for path in ["app.yaml", "app.yml", "APP.YAML", "settings/app.Yml"] {
        let settings = config().file_text(path, text).load().unwrap();
        let shop = settings.section::<Shop>("shop").unwrap().value;
        assert_eq!(shop.max_orders, 2, "{path}");
    }

    for path in ["app.toml", "app", "yaml"] {
        let error = config().file_text(path, text).load().unwrap_err();
        assert_eq!(error.reason, "invalid TOML", "{path}");
    }
}

#[test]
fn a_named_format_reads_a_path_as_yaml_whatever_its_extension() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings");
    fs::write(&path, "shop:\n  max_orders: 2\n").unwrap();
    let text = "shop:\n  max_orders: 3\n";
    let base = || isolated(&dir).format(FileFormat::Yaml);

    // The format can be named before the file or after it.
    for (expected, config) in [
        (2, base().file(&path)),
        (2, isolated(&dir).file(&path).format(FileFormat::Yaml)),
        (2, base().optional_file(&path)),
        (
            2,
            isolated(&dir).optional_file(&path).format(FileFormat::Yaml),
        ),
        (3, base().file_text(&path, text)),
        (
            3,
            isolated(&dir)
                .file_text(&path, text)
                .format(FileFormat::Yaml),
        ),
    ] {
        let settings = config.load().unwrap();
        let shop = settings.section::<Shop>("shop").unwrap().value;
        assert_eq!(shop.max_orders, expected);
    }

    // The format also wins over a `.toml` extension.
    let settings = config()
        .format(FileFormat::Yaml)
        .file_text("app.toml", text)
        .load()
        .unwrap();
    let shop = settings.section::<Shop>("shop").unwrap().value;
    assert_eq!(shop.max_orders, 3);
}

#[test]
fn a_yaml_file_and_its_profile_file_are_read_as_yaml() {
    for (name, profile_name, format) in [
        ("app.yaml", "app.test.yaml", None),
        ("app", "app.test", Some(FileFormat::Yaml)),
    ] {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(name);
        let base = || match format {
            Some(format) => isolated(&dir).format(format),
            None => isolated(&dir),
        };

        let missing = base()
            .default_value("shop.max_orders", 7)
            .optional_file(&path);
        let settings = missing.load().unwrap();
        let shop = settings.section::<Shop>("shop").unwrap().value;
        assert_eq!(shop.max_orders, 7, "{name}");

        fs::write(&path, "shop:\n  max_orders: 2\n  label: base\n").unwrap();
        fs::write(dir.path().join(profile_name), "shop:\n  label: profile\n").unwrap();
        let settings = base().file(&path).profile("test").load().unwrap();
        let shop = settings.section::<Shop>("shop").unwrap().value;
        assert_eq!(shop.max_orders, 2, "{name}");
        assert_eq!(shop.label.as_deref(), Some("profile"), "{name}");
    }
}

#[test]
fn an_empty_yaml_value_never_erases_a_table_of_a_lower_layer() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("app.yaml");
    let text = "shop:\n  max_orders: 3\n  label: base\n  limits:\n    daily: 9\n";
    fs::write(&path, text).unwrap();
    let load = |profile: &str, variables: &[(&str, &str)]| {
        fs::write(dir.path().join("app.test.yaml"), profile).unwrap();
        let config = isolated(&dir).file(&path).profile("test");
        let settings = config.environment(variables.to_vec()).load().unwrap();

        settings.section::<Untyped>("shop").unwrap().value.value
    };

    // These are sections whose keys are all commented out.
    let base = json!({ "max_orders": 3, "label": "base", "limits": { "daily": 9 } });
    for profile in [
        "shop:\n  # max_orders: 4\n",
        "shop:\n  limits:\n    # daily: 1\n",
    ] {
        assert_eq!(load(profile, &[]), base, "{profile}");
    }

    let shop = load("shop:\n", &[(MAX_ORDERS_VARIABLE, "5")]);
    assert_eq!(shop["max_orders"], json!(5));
    assert_eq!(shop["label"], json!("base"));

    // An empty value replaces any value that is not a table.
    let profile = "shop:\n  label:\n  limits:\n    daily: ~\n";
    let expected = json!({ "max_orders": 3, "label": null, "limits": { "daily": null } });
    assert_eq!(load(profile, &[]), expected);

    // Without a lower layer, a section is an empty table and a deeper key is empty.
    assert_eq!(section_of("s:\n  # a: 1\n"), json!({}));
    assert_eq!(section_of("s:\n  limits:\n"), json!({ "limits": null }));
}
