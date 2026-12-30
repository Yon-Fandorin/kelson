//! The key, origin and collection of validation failures, and what their errors keep private.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

use kelson_config::{
    serde::Deserialize,
    validator::{Validate, ValidationError},
};
use tempfile::TempDir;

use crate::{
    fixtures::{Shop, Store},
    support::{MARKER, assert_redacted, isolated},
};

#[derive(Deserialize, Validate)]
struct Catalog {
    #[validate(nested)]
    _tmp_validator: Vec<Store>,
}

#[test]
fn validation_shows_the_message_but_hides_values_and_parameters() {
    #[derive(Deserialize, Validate)]
    struct Login {
        #[validate(length(max = 4, message = "choose a shorter password"))]
        password: String,
    }

    let dir = TempDir::new().unwrap();
    let settings = isolated(&dir)
        .override_value("login.password", MARKER)
        .load()
        .unwrap();
    let error = settings.section::<Login>("login").unwrap_err();
    assert_eq!(error.origin, "overrides");
    assert_eq!(error.key, "login.password");
    assert_eq!(error.reason, "invalid length");
    assert_eq!(error.message.as_deref(), Some("choose a shorter password"));
    assert_eq!(
        error.to_string(),
        "overrides (login.password): invalid length: choose a shorter password"
    );
    assert_redacted(&error);
}

#[test]
fn range_errors_accept_the_integer_limits() {
    #[derive(Deserialize, Validate)]
    struct Limits {
        #[validate(range(max = 10))]
        count: u128,
        #[validate(range(min = 0))]
        offset: i128,
    }

    let dir = TempDir::new().unwrap();
    for (key, count, offset) in [
        ("limits.count", u128::from(u64::MAX), 5),
        ("limits.offset", 5, i128::from(i64::MIN)),
    ] {
        let invalid = isolated(&dir)
            .override_value("limits.count", count)
            .override_value("limits.offset", offset);
        let settings = invalid.load().unwrap();
        let error = settings.section::<Limits>("limits").unwrap_err();
        assert_eq!(error.key, key);
        assert_eq!(error.origin, "overrides");
        assert_eq!(error.reason, "outside the allowed range");

        let settings = invalid.override_value(key, 5).load().unwrap();
        let limits = settings.section::<Limits>("limits").unwrap();
        assert_eq!(limits.value.count, 5);
        assert_eq!(limits.value.offset, 5);
    }
}

#[test]
fn validation_never_treats_a_map_position_as_a_key() {
    #[derive(Deserialize, Validate)]
    struct Directory {
        #[validate(nested)]
        stores: BTreeMap<String, Store>,
    }

    let dir = TempDir::new().unwrap();
    let settings = isolated(&dir)
        .default_value("shop.stores.-west.name", "x")
        .override_value("shop.stores.0.name", "east")
        .load()
        .unwrap();
    let error = settings.section::<Directory>("shop").unwrap_err();
    assert_eq!(error.origin, "merged settings");
    assert_eq!(error.key, "shop.stores");
    assert_eq!(error.reason, "validation failed");
}

#[test]
fn a_list_reports_its_lowest_failing_position() {
    #[derive(Deserialize, Validate)]
    struct Chain {
        #[validate(nested)]
        stores: Vec<Store>,
    }

    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("kelson.toml"),
        "shop.stores = [{name='x'}, {name='ok'}, {name='y'}]",
    )
    .unwrap();
    let settings = isolated(&dir).load().unwrap();
    let error = settings.section::<Chain>("shop").err().unwrap();
    assert_eq!(error.key, "shop.stores.0.name");
}

#[test]
fn a_field_with_several_failed_rules_reports_the_first() {
    #[derive(Deserialize, Validate)]
    struct Contact {
        #[validate(length(min = 5), email(message = "use an email address"))]
        address: String,
    }

    let dir = TempDir::new().unwrap();
    let settings = isolated(&dir)
        .override_value("contact.address", "x")
        .load()
        .unwrap();
    let error = settings.section::<Contact>("contact").err().unwrap();
    assert_eq!(error.key, "contact.address");
    assert_eq!(error.reason, "invalid length");
    assert_eq!(error.message, None);
}

#[test]
fn struct_level_rules_report_the_enclosing_table() {
    #[derive(Deserialize, Validate)]
    #[validate(schema(function = "reject_reversed"))]
    struct Window {
        start: u8,
        end: u8,
    }

    fn reject_reversed(window: &Window) -> Result<(), ValidationError> {
        if window.start > window.end {
            let mut error = ValidationError::new("reversed")
                .with_message("start\nmust precede\u{2028}end".into());
            error.add_param("source".into(), &MARKER);

            return Err(error);
        }

        Ok(())
    }

    let dir = TempDir::new().unwrap();
    let settings = isolated(&dir)
        .default_value("shop.start", 2)
        .default_value("shop.end", 1)
        .load()
        .unwrap();
    let error = settings.section::<Window>("shop").unwrap_err();
    assert_eq!(error.origin, "defaults");
    assert_eq!(error.key, "shop");
    assert_eq!(error.reason, "validation failed");
    assert_eq!(
        error.message.as_deref(),
        Some(r"start\nmust precede\u{2028}end")
    );
    assert_eq!(
        error.to_string(),
        r"defaults (shop): validation failed: start\nmust precede\u{2028}end"
    );
    assert_redacted(&error);
}

#[test]
fn validation_reports_the_first_field_by_name() {
    // The fields are declared in reverse so that declaration order and name order differ. Six
    // failing fields make an unordered pick unlikely to pass.
    #[derive(Deserialize, Validate)]
    struct Limits {
        #[validate(range(min = 1))]
        foxtrot: u8,
        #[validate(range(min = 1))]
        echo: u8,
        #[validate(range(min = 1))]
        delta: u8,
        #[validate(range(min = 1))]
        charlie: u8,
        #[validate(range(min = 1))]
        bravo: u8,
        #[validate(range(min = 1))]
        alpha: u8,
    }

    let dir = TempDir::new().unwrap();
    let mut config = isolated(&dir);
    for name in ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot"] {
        config = config.default_value(&format!("limits.{name}"), 0);
    }

    let settings = config.load().unwrap();
    // Each call collects the failures into a new `HashMap` with its own iteration order.
    for _ in 0..32 {
        let error = settings.section::<Limits>("limits").unwrap_err();
        assert_eq!(error.key, "limits.alpha");
    }
}

#[test]
fn raw_identifier_fields_report_the_toml_key() {
    #[derive(Deserialize, Validate)]
    struct Product {
        #[validate(length(min = 2))]
        r#type: String,
    }

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    fs::write(&path, "shop.type = 'x'").unwrap();
    let settings = isolated(&dir).load().unwrap();
    let error = settings.section::<Product>("shop").unwrap_err();
    assert_eq!(error.origin, path.display().to_string());
    assert_eq!(error.key, "shop.type");
    assert_eq!(error.reason, "invalid length");
}

#[test]
fn a_missing_element_field_is_located_at_its_array() {
    #[derive(Deserialize, Validate)]
    struct Contact {
        #[validate(required(message = "supply an email address"))]
        email: Option<String>,
    }

    #[derive(Deserialize, Validate)]
    struct Book {
        #[validate(nested)]
        contacts: Vec<Contact>,
    }

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    fs::write(&path, "book.contacts = [{ email = 'a@example.org' }, {}]").unwrap();
    let settings = isolated(&dir).load().unwrap();
    let error = settings.section::<Book>("book").unwrap_err();
    assert_eq!(error.origin, path.display().to_string());
    assert_eq!(error.key, "book.contacts.1.email");
    assert_eq!(error.collection.as_deref(), Some("book.contacts"));
    assert_eq!(error.reason, "missing required value");
    assert_eq!(error.message.as_deref(), Some("supply an email address"));
}

#[test]
fn top_level_and_nested_lists_report_the_failing_index() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    let config = isolated(&dir);
    fs::write(&path, "stores = [{name = 'ok'}, {name = 'x'}]").unwrap();
    let settings = config.load().unwrap();
    let error = settings.section::<Vec<Store>>("stores").unwrap_err();
    assert_eq!(error.key, "stores.1.name");
    assert_eq!(error.collection.as_deref(), Some("stores"));
    assert_eq!(error.origin, path.display().to_string());
    assert_eq!(error.reason, "invalid length");

    fs::write(&path, "stores = [[{name = 'x'}]]").unwrap();
    let settings = config.load().unwrap();
    let error = settings.section::<Vec<Vec<Store>>>("stores").unwrap_err();
    assert_eq!(error.key, "stores.0.0.name");
    assert_eq!(error.collection.as_deref(), Some("stores"));

    fs::write(path, "stores = [{name = 'ok'}]").unwrap();
    let settings = config.load().unwrap();
    let stores = settings.section::<Vec<Store>>("stores").unwrap();
    assert_eq!(stores.value[0].name, "ok");
}

#[test]
fn validation_indices_follow_the_typed_collection_order() {
    #[derive(Deserialize, Validate)]
    struct Directory {
        #[validate(nested)]
        stores: BTreeSet<Store>,
    }

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    fs::write(&path, "shop.stores = [{name = 'west'}, {name = 'a'}]").unwrap();
    let settings = isolated(&dir)
        .default_value("shop.max_orders", 1)
        .load()
        .unwrap();

    let sorted = settings.section::<Directory>("shop").unwrap_err();
    let ordered = settings.section::<Shop>("shop").unwrap_err();
    assert_eq!(sorted.collection.as_deref(), Some("shop.stores"));
    assert_eq!(sorted.key, "shop.stores.0.name");
    assert_eq!(ordered.key, "shop.stores.1.name");
    assert_eq!(sorted.origin, path.display().to_string());
    assert_eq!(ordered.origin, sorted.origin);
}

#[test]
fn a_real_field_can_have_the_validators_internal_list_name() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("kelson.toml"),
        "shop._tmp_validator = [{name='x'}]",
    )
    .unwrap();
    let settings = isolated(&dir).load().unwrap();
    let error = settings.section::<Catalog>("shop").unwrap_err();
    assert_eq!(error.key, "shop._tmp_validator.0.name");
    assert_eq!(error.collection.as_deref(), Some("shop._tmp_validator"));
}

#[test]
fn nested_validation_can_collapse_a_reserved_field_to_its_parent() {
    #[derive(Deserialize, Validate)]
    struct ShopCatalog {
        #[validate(nested)]
        catalog: Catalog,
    }

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    fs::write(&path, "shop.catalog._tmp_validator = [{name='x'}]").unwrap();
    let settings = isolated(&dir).load().unwrap();
    let error = settings.section::<ShopCatalog>("shop").unwrap_err();
    assert_eq!(error.origin, path.display().to_string());
    assert_eq!(error.key, "shop.catalog");
    assert_eq!(error.reason, "validation failed");
}
