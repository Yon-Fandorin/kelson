//! Decoding the merged values into typed settings.

use std::fs;

use kelson_config::{
    Config,
    serde::{Deserialize, Deserializer, de::Error as _},
    validator::Validate,
};
use tempfile::TempDir;

use crate::{fixtures::MAX_ORDERS_VARIABLE, support::isolated};

#[test]
fn duplicate_aliases_report_the_second_input_key() {
    #[derive(Deserialize, Validate)]
    struct Limits {
        #[serde(alias = "limit", alias = "orders")]
        max_orders: u16,
    }

    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("kelson.toml"), "shop.limit = 1").unwrap();
    let variable = "KELSON__SHOP__ORDERS";
    let settings = isolated(&dir)
        .environment([(variable, "2")])
        .load()
        .unwrap();
    let error = settings.section::<Limits>("shop").unwrap_err();
    assert_eq!(error.key, "shop.orders");
    assert_eq!(error.origin, variable);
    assert_eq!(error.reason, "duplicate key");

    let settings = isolated(&dir).load().unwrap();
    let limits = settings.section::<Limits>("shop").unwrap();
    assert_eq!(limits.value.max_orders, 1);
}

#[test]
fn load_checks_only_the_integers_left_after_merging() {
    #[derive(Deserialize, Validate)]
    struct Limits {
        counts: Vec<u128>,
        offset: i128,
    }

    let dir = TempDir::new().unwrap();
    let max = u128::from(u64::MAX);
    let defaults = || isolated(&dir).default_value("limits.counts", [0, max + 1]);
    let error = defaults().load().unwrap_err();
    assert_eq!(error.origin, "defaults");
    assert_eq!(error.key, "limits.counts.1");
    assert_eq!(error.reason, "integer out of range");
    assert!(!format!("{error:?}").contains(&(max + 1).to_string()));

    for offset in [i128::from(i64::MIN) - 1, i128::from(u64::MAX) + 1] {
        let config = defaults()
            .override_value("limits.counts", [0, max])
            .override_value("limits.offset", offset);
        let error = config.load().unwrap_err();
        assert_eq!(error.origin, "overrides");
        assert_eq!(error.key, "limits.offset");
        assert_eq!(error.reason, "integer out of range");

        let settings = config
            .override_value("limits.offset", i128::from(u64::MAX))
            .load()
            .unwrap();
        let limits = settings.section::<Limits>("limits").unwrap().value;
        assert_eq!(limits.counts, [0, max]);
        assert_eq!(limits.offset, i128::from(u64::MAX));
    }
}

#[test]
fn small_128_bit_integers_fit_narrower_fields_and_floats() {
    #[derive(Deserialize, Validate)]
    struct Limits {
        count: u16,
        ratio: f64,
    }

    let dir = TempDir::new().unwrap();
    for config in [
        isolated(&dir)
            .default_value("limits.count", 5u128)
            .override_value("limits.ratio", 5i128),
        isolated(&dir)
            .default_value("limits.count", 5i128)
            .override_value("limits.ratio", 5u128),
    ] {
        let settings = config.load().unwrap();
        let limits = settings.section::<Limits>("limits").unwrap().value;
        assert_eq!(limits.count, 5);
        assert_eq!(limits.ratio, 5.0);
    }
}

// Enabling `serde_json/arbitrary_precision` makes JSON numbers serialize as maps.
#[test]
fn decimal_overrides_decode_through_buffered_fields() {
    #[derive(Deserialize)]
    struct Amount {
        value: f64,
    }

    #[derive(Deserialize)]
    struct Flat {
        #[serde(flatten)]
        amount: Amount,
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Untagged {
        Number(f64),
    }

    #[derive(Deserialize)]
    #[serde(tag = "kind")]
    enum Tagged {
        Amount { value: f64 },
    }

    #[derive(Deserialize, Validate)]
    struct Rates {
        flat: Flat,
        tagged: Tagged,
        scalar: Untagged,
    }

    for (number, expected) in [("1.25", 1.25), ("1e-2", 0.01)] {
        let value: serde_json::Value = serde_json::from_str(number).unwrap();
        let settings = Config::new()
            .without_files()
            .without_environment()
            .override_value("rates.flat.value", &value)
            .override_value("rates.tagged.kind", "Amount")
            .override_value("rates.tagged.value", &value)
            .override_value("rates.scalar", value)
            .load()
            .unwrap();

        let rates = settings.section::<Rates>("rates").unwrap().value;
        let Tagged::Amount { value: tagged } = rates.tagged;
        let Untagged::Number(scalar) = rates.scalar;

        assert_eq!(rates.flat.amount.value, expected);
        assert_eq!(tagged, expected);
        assert_eq!(scalar, expected);
    }
}

#[test]
fn fixed_arrays_and_tuples_require_the_exact_length() {
    #[derive(Deserialize, Validate)]
    struct Network {
        ports: [u16; 1],
        pair: (u16, u16),
    }

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    let config = isolated(&dir);

    for (ports, pair, key) in [
        ("[]", "[1, 2]", "net.ports"),
        ("[80, 443]", "[1, 2]", "net.ports"),
        ("[80]", "[1]", "net.pair"),
        ("[80]", "[1, 2, 3]", "net.pair"),
    ] {
        fs::write(&path, format!("net.ports = {ports}\nnet.pair = {pair}")).unwrap();
        let settings = config.load().unwrap();
        let error = settings.section::<Network>("net").unwrap_err();
        assert_eq!(error.origin, path.display().to_string());
        assert_eq!(error.key, key);
        assert_eq!(error.reason, "wrong length");
    }

    fs::write(path, "net.ports = [80]\nnet.pair = [1, 2]").unwrap();
    let settings = config.load().unwrap();
    let network = settings.section::<Network>("net").unwrap().value;
    assert_eq!(network.ports, [80]);
    assert_eq!(network.pair, (1, 2));
}

#[test]
fn external_enum_tags_must_be_unambiguous_and_appear_in_warnings() {
    #[derive(Deserialize)]
    enum Mode {
        #[serde(rename = "local.tcp")]
        Local {
            port: u16,
        },
        Remote(String),
    }

    #[derive(Deserialize, Validate)]
    struct Service {
        mode: Mode,
    }

    let dir = TempDir::new().unwrap();
    let base = dir.path().join("kelson.toml");
    let profile = dir.path().join("kelson.dev.toml");
    fs::write(&base, "service.mode.'local.tcp'.port = 80").unwrap();
    fs::write(&profile, "service.mode.Remote = 'example.org'").unwrap();

    let config = isolated(&dir).profile("dev");
    let settings = config.load().unwrap();
    let error = settings.section::<Service>("service").unwrap_err();
    assert_eq!(error.key, "service.mode");
    assert_eq!(error.reason, "expected one enum variant");
    assert_eq!(error.origin, "merged settings");

    fs::write(&profile, "service.mode.'local.tcp' = [80]").unwrap();
    let settings = config.load().unwrap();
    let error = settings.section::<Service>("service").unwrap_err();
    assert_eq!(error.key, r#"service.mode."local.tcp""#);
    assert_eq!(error.reason, "wrong type");

    fs::write(&profile, "service.mode.'local.tcp'.typo = true").unwrap();
    let settings = config.load().unwrap();
    let service = settings.section::<Service>("service").unwrap();
    assert!(matches!(service.value.mode, Mode::Local { port: 80 }));
    assert_eq!(service.warnings.len(), 1);
    assert_eq!(service.warnings[0].key, r#"service.mode."local.tcp".typo"#);
    assert_eq!(service.warnings[0].origin, profile.display().to_string());

    fs::write(base, "service.mode.Remote = 'example.org'").unwrap();
    fs::write(profile, "").unwrap();
    let settings = config.load().unwrap();
    let service = settings.section::<Service>("service").unwrap();
    assert!(matches!(service.value.mode, Mode::Remote(host) if host == "example.org"));
}

#[test]
fn unit_variants_require_a_known_name_and_reject_numeric_indices() {
    #[derive(Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Format {
        Text,
        Json,
    }

    #[derive(Deserialize, Validate)]
    struct Log {
        format: Format,
    }

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    let config = isolated(&dir);

    fs::write(&path, "log.format = 'json'").unwrap();
    let log = config.load().unwrap().section::<Log>("log").unwrap().value;
    assert!(matches!(log.format, Format::Json));

    fs::write(&path, "log.format = 'xml'").unwrap();
    let settings = config.load().unwrap();
    let error = settings.section::<Log>("log").unwrap_err();
    assert_eq!(error.origin, path.display().to_string());
    assert_eq!(error.key, "log.format");
    assert_eq!(error.reason, "unknown variant");

    for config in [
        isolated(&dir).override_value("log.format", 1u8),
        isolated(&dir).override_value("log.format", 1u16),
        isolated(&dir).override_value("log.format", 1u32),
        isolated(&dir).override_value("log.format", 1u64),
    ] {
        let settings = config.load().unwrap();
        let error = settings.section::<Log>("log").unwrap_err();
        assert_eq!(error.key, "log.format");
        assert_eq!(error.reason, "wrong type");
    }
}

#[test]
fn an_internal_tag_rejects_a_numeric_index() {
    #[derive(Debug, Deserialize)]
    #[serde(tag = "kind")]
    enum Sink {
        Text,
        Json,
    }

    #[derive(Debug, Deserialize, Validate)]
    struct Log {
        #[expect(dead_code, reason = "only the failure matters")]
        sink: Sink,
    }

    let dir = TempDir::new().unwrap();
    let settings = isolated(&dir)
        .parsed_file(
            "app.json",
            serde_json::json!({ "log": { "sink": { "kind": 1 } } }),
        )
        .load()
        .unwrap();
    let error = settings.section::<Log>("log").unwrap_err();

    assert_eq!(error.key, "log.sink.kind");
    assert_eq!(error.reason, "wrong type");
}

#[test]
fn recovered_errors_do_not_change_later_diagnostics() {
    #[derive(Deserialize, Validate)]
    struct Cart {
        #[serde(deserialize_with = "read_items")]
        items: Option<Vec<u16>>,
        max_orders: u16,
    }

    fn read_items<'de, D: Deserializer<'de>>(decoder: D) -> Result<Option<Vec<u16>>, D::Error> {
        Ok(Vec::deserialize(decoder).ok())
    }

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    fs::write(&path, "shop.items = ['bad']").unwrap();
    let config = isolated(&dir).environment([(MAX_ORDERS_VARIABLE, "bad")]);
    let error = config.load().unwrap().section::<Cart>("shop").unwrap_err();
    assert_eq!(error.origin, MAX_ORDERS_VARIABLE);
    assert_eq!(error.key, "shop.max_orders");

    let typo = "KELSON__SHOP__TYPO";
    let config = config.environment([(MAX_ORDERS_VARIABLE, "7"), (typo, "unused")]);
    let cart = config.load().unwrap().section::<Cart>("shop").unwrap();
    assert_eq!(cart.value.items, None);
    assert_eq!(cart.value.max_orders, 7);
    assert_eq!(cart.warnings.len(), 1);
    assert_eq!(cart.warnings[0].key, "shop.typo");
    assert_eq!(cart.warnings[0].origin, typo);
}

#[test]
fn recovered_array_elements_leave_the_next_index_intact() {
    #[derive(Deserialize, Validate)]
    struct Batch {
        items: Vec<Entry>,
    }

    struct Entry(u16);

    impl<'de> Deserialize<'de> for Entry {
        fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
            let values = Vec::<u16>::deserialize(decoder).unwrap_or_default();
            if values.len() > 1 {
                return Err(D::Error::custom("expected one item"));
            }

            Ok(Self(values.first().copied().unwrap_or_default()))
        }
    }

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("kelson.toml");
    fs::write(&path, "batch.items = [['bad'], [1, 2]]").unwrap();
    let config = isolated(&dir);
    let error = config
        .load()
        .unwrap()
        .section::<Batch>("batch")
        .unwrap_err();
    assert_eq!(error.key, "batch.items.1");
    assert_eq!(error.origin, path.display().to_string());

    fs::write(path, "batch.items = [['bad'], [1]]").unwrap();
    let batch = config
        .load()
        .unwrap()
        .section::<Batch>("batch")
        .unwrap()
        .value;
    assert_eq!(batch.items[0].0, 0);
    assert_eq!(batch.items[1].0, 1);
}
