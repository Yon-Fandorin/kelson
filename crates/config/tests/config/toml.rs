//! Reads TOML dates, times and numbers.

use std::fs;

use kelson_config::{serde::Deserialize, validator::Validate};
use tempfile::TempDir;

use crate::{fixtures::Shop, support::isolated};

#[test]
fn toml_dates_replace_tables_and_can_be_replaced_by_tables() {
    #[derive(Deserialize, Validate)]
    struct Calendar {
        day: String,
        times: Vec<String>,
    }

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    fs::write(
        &path,
        r#"
        shop = 2026-01-01
        calendar.day = 2026-01-02
        calendar.times = [12:00:00, 2026-01-02T12:00:00Z]
    "#,
    )
    .unwrap();

    let config = isolated(&dir)
        .default_value("shop.max_orders", 5)
        .default_value("shop.label", "${UNSET}");

    let settings = config.load().unwrap();
    let error = settings.section::<Shop>("shop").unwrap_err();
    assert_eq!(error.origin, path.display().to_string());
    assert_eq!(error.key, "shop");
    assert_eq!(error.reason, "wrong type");

    let calendar = settings.section::<Calendar>("calendar").unwrap().value;
    assert_eq!(calendar.day, "2026-01-02");
    assert_eq!(calendar.times, ["12:00:00", "2026-01-02T12:00:00Z"]);

    let settings = config.override_value("shop.max_orders", 8).load().unwrap();
    let shop = settings.section::<Shop>("shop").unwrap();
    assert_eq!(shop.value.max_orders, 8);
    assert!(shop.warnings.is_empty());
}

#[test]
fn toml_numbers_respect_radix_and_reject_overflow() {
    #[derive(Deserialize, Validate)]
    struct Limits {
        count: i64,
        ratio: f64,
    }

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    let config = isolated(&dir);

    for number in ["9223372036854775808", "1.0e999"] {
        fs::write(&path, format!("limits.count = [1, {number}]")).unwrap();
        let error = config.load().unwrap_err();
        assert_eq!(error.origin, path.display().to_string());
        assert_eq!(error.key, "limits.count.1");
        assert_eq!(error.reason, "TOML number out of range");
    }

    for (ratio, expected) in [("1.25", 1.25), ("inf", f64::INFINITY)] {
        fs::write(
            &path,
            format!("limits.count = 0xff\nlimits.ratio = {ratio}"),
        )
        .unwrap();
        let limits = config
            .load()
            .unwrap()
            .section::<Limits>("limits")
            .unwrap()
            .value;
        assert_eq!(limits.count, 255);
        assert_eq!(limits.ratio, expected);
    }
}
