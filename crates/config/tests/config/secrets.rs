//! Checks how settings load secrets and keep them out of diagnostics.

use std::fs;

#[cfg(feature = "schema")]
use kelson_config::Config;
use kelson_config::{
    SecretString,
    serde::{Deserialize, Deserializer},
    validator::Validate,
};
use tempfile::TempDir;

use crate::{
    fixtures::Credentials,
    support::{MARKER, assert_redacted, isolated},
};

#[test]
fn secret_debug_hides_inline_values_and_file_contents() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("password"), format!("{MARKER}\n")).unwrap();

    for input in [MARKER, "${file:password}", "${UNSET:-${PASSWORD}}"] {
        let config = isolated(&dir)
            .environment([("PASSWORD", MARKER)])
            .override_value("db.password", input)
            .override_value("db.typo", MARKER);
        let settings = config.load().unwrap();
        let db = settings.section::<Credentials>("db").unwrap();

        assert_eq!(db.value.password.expose_secret(), MARKER, "{input}");
        assert_eq!(format!("{:?}", db.value.password), "[REDACTED]");
        assert!(!format!("{config:?} {settings:?} {db:?} {:#?}", db.value).contains(MARKER));
        assert_eq!(db.warnings.len(), 1);
        assert_redacted(&db.warnings[0]);
    }
}

#[test]
fn a_secret_keeps_the_text_that_its_input_holds() {
    let dir = TempDir::new().unwrap();
    for text in ["file:/run/secrets/db", "literal:value", "0012", "true"] {
        let settings = isolated(&dir)
            .environment([("PASSWORD", text)])
            .override_value("db.password", "${PASSWORD}")
            .load()
            .unwrap();
        let db = settings.section::<Credentials>("db").unwrap().value;
        assert_eq!(db.password.expose_secret(), text);

        let settings = isolated(&dir)
            .override_value("db.password", text)
            .load()
            .unwrap();
        let db = settings.section::<Credentials>("db").unwrap().value;
        assert_eq!(db.password.expose_secret(), text);
    }
}

#[test]
fn empty_and_non_string_secrets_are_rejected() {
    let dir = TempDir::new().unwrap();
    let name = "KELSON__DB__PASSWORD";
    for input in ["", "${EMPTY}", "${UNSET:-}"] {
        let settings = isolated(&dir)
            .environment([(name, input), ("EMPTY", "")])
            .load()
            .unwrap();
        let error = settings.section::<Credentials>("db").unwrap_err();
        assert_eq!(error.origin, name);
        assert_eq!(error.key, "db.password");
        assert_eq!(error.reason, "empty secret", "{input:?}");
        assert_redacted(&error);
    }

    // A number or boolean of a file has a type of its own, unlike the text of a variable.
    let path = dir.path().join("kelson.toml");
    for input in ["true", "918273645", "1.5"] {
        fs::write(&path, format!("db.password = {input}")).unwrap();
        let settings = isolated(&dir).load().unwrap();
        let error = settings.section::<Credentials>("db").unwrap_err();
        assert_eq!(error.origin, path.display().to_string());
        assert_eq!(error.key, "db.password");
        assert_eq!(error.reason, "wrong type", "{input}");
        assert!(!format!("{error} {error:?}").contains(input), "{input}");
    }
}

#[test]
fn a_secret_takes_a_variable_as_written() {
    #[derive(Debug, Deserialize, Validate)]
    struct Secrets {
        password: SecretString,
        token: Option<SecretString>,
    }

    let dir = TempDir::new().unwrap();
    for text in ["918273645", "0012", "true", "1.50", "1_000"] {
        let settings = isolated(&dir)
            .environment([("KELSON__DB__PASSWORD", text), ("KELSON__DB__TOKEN", text)])
            .load()
            .unwrap();
        let db = settings.section::<Secrets>("db").unwrap();
        assert_eq!(db.value.password.expose_secret(), text);
        assert_eq!(db.value.token.as_ref().unwrap().expose_secret(), text);
        assert!(!format!("{settings:?} {db:?} {:?}", db.value).contains(text));
    }
}

#[test]
fn a_missing_secret_field_is_reported_as_missing() {
    #[derive(Debug, Deserialize, Validate)]
    struct Flattened {
        #[serde(flatten)]
        _db: Credentials,
    }

    #[derive(Debug, Deserialize)]
    #[serde(tag = "kind")]
    enum Login {
        Password {
            #[expect(dead_code, reason = "only the failure matters")]
            password: SecretString,
        },
    }

    #[derive(Debug, Deserialize, Validate)]
    struct Tagged {
        #[expect(dead_code, reason = "only the failure matters")]
        login: Login,
    }

    #[derive(Deserialize, Validate)]
    struct Optional {
        password: Option<SecretString>,
    }

    let dir = TempDir::new().unwrap();
    let settings = isolated(&dir)
        .override_value("db.user", "app")
        .override_value("db.login.kind", "Password")
        .load()
        .unwrap();
    let errors = [
        settings.section::<Credentials>("db").unwrap_err(),
        settings.section::<Flattened>("db").unwrap_err(),
        settings.section::<Tagged>("db").unwrap_err(),
    ]
    .map(|error| (error.key, error.reason));
    assert_eq!(
        errors,
        ["db.password", "db.password", "db.login.password"]
            .map(|key| (key.to_owned(), "missing required key"))
    );

    let db = settings.section::<Optional>("db").unwrap().value;
    assert!(db.password.is_none());
}

#[test]
fn secret_errors_distinguish_dotted_keys_and_report_array_indices() {
    #[derive(Deserialize, Validate)]
    struct Connections {
        #[serde(rename = "db.password")]
        dotted: SecretString,
        db: Credentials,
        backups: Vec<Option<SecretString>>,
    }

    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("kelson.prod.toml"),
        r#"[app]
        "db.password" = "${VALUE}"
        db.password = "${VALUE}"
        backups = ["${VALUE}", "${EMPTY}"]
        "#,
    )
    .unwrap();

    let config = isolated(&dir)
        .profile("prod")
        .environment([("VALUE", MARKER), ("EMPTY", "")]);
    let error = config
        .load()
        .unwrap()
        .section::<Connections>("app")
        .unwrap_err();
    assert!(error.origin.ends_with("kelson.prod.toml"));
    assert_eq!(error.key, "app.backups.1");
    assert_eq!(error.reason, "empty secret");
    assert_redacted(&error);

    let updated = config
        .environment([("VALUE", MARKER), ("EMPTY", "second")])
        .load()
        .unwrap();
    let app = updated.section::<Connections>("app").unwrap().value;
    assert_eq!(app.dotted.expose_secret(), MARKER);
    assert_eq!(app.db.password.expose_secret(), MARKER);
    assert_eq!(app.backups[1].as_ref().unwrap().expose_secret(), "second");
}

#[test]
fn recovering_a_secret_error_restores_the_next_fields_path() {
    #[derive(Deserialize, Validate)]
    struct Connection {
        #[serde(deserialize_with = "optional_secret")]
        backup: Option<SecretString>,
        password: SecretString,
    }

    fn optional_secret<'de, D: Deserializer<'de>>(
        decoder: D,
    ) -> Result<Option<SecretString>, D::Error> {
        Ok(SecretString::deserialize(decoder).ok())
    }

    let dir = TempDir::new().unwrap();
    let config = isolated(&dir)
        .default_value("db.backup", "")
        .environment([("KELSON__DB__PASSWORD", "")]);
    let error = config
        .load()
        .unwrap()
        .section::<Connection>("db")
        .unwrap_err();
    assert_eq!(error.origin, "KELSON__DB__PASSWORD");
    assert_eq!(error.key, "db.password");
    assert_eq!(error.reason, "empty secret");

    let updated = config
        .override_value("db.password", "password")
        .load()
        .unwrap();
    let db = updated.section::<Connection>("db").unwrap().value;
    assert!(db.backup.is_none());
    assert_eq!(db.password.expose_secret(), "password");
}

#[test]
fn a_flattened_secret_stays_hidden() {
    #[derive(Debug, Deserialize, Validate)]
    struct Buffered {
        #[serde(flatten)]
        db: Credentials,
    }

    let dir = TempDir::new().unwrap();
    let settings = isolated(&dir)
        .override_value("db.password", MARKER)
        .load()
        .unwrap();
    let section = settings.section::<Buffered>("db").unwrap();
    assert_eq!(section.value.db.password.expose_secret(), MARKER);
    assert!(!format!("{section:?} {:?}", section.value).contains(MARKER));
}

#[cfg(feature = "schema")]
#[test]
fn secret_schema_only_describes_string_input() {
    let schema = Config::new().schema::<Credentials>().to_value();
    let password = &schema["properties"]["password"];
    assert_eq!(password["type"], "string");
    assert!(password.get("default").is_none());
    assert!(password.get("examples").is_none());
}
