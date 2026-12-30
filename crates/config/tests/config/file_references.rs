//! `${file:path}` references: which file a path names, which files are read and what a failure
//! shows.

use std::fs;
#[cfg(unix)]
use std::{path::Path, process::Command, sync::mpsc, thread, time::Duration};

use kelson_config::{Config, Diagnostic};
use tempfile::TempDir;

use crate::{
    fixtures::Text,
    support::{MARKER, assert_redacted, isolated},
};

const LIMIT_BYTES: usize = 1024 * 1024;

fn value_of(config: &Config) -> Result<String, Diagnostic> {
    Ok(config.load()?.section::<Text>("section")?.value.value)
}

// Loads `text` as `section.value` with `dir` as the settings directory.
fn expand(dir: &TempDir, text: &str) -> Result<String, Diagnostic> {
    value_of(&isolated(dir).override_value("section.value", text))
}

#[expect(clippy::panic, reason = "a helper that only the tests call")]
#[track_caller]
fn assert_rejected(dir: &TempDir, text: &str, reason: &str) {
    let Err(error) = expand(dir, text) else {
        panic!("{text:?} was accepted");
    };

    assert_eq!(error.origin, "overrides", "{text}");
    assert_eq!(error.key, "section.value", "{text}");
    assert_eq!(error.reason, reason, "{text}");
    assert_eq!(error.message, None, "{text}");
    assert_redacted(&error);
    let shown = format!("{error} {error:?}");
    let directory = dir.path().display().to_string();
    assert!(!shown.contains(&directory), "{text}: {shown}");
}

#[test]
fn a_relative_path_starts_at_the_settings_directory_in_every_layer() {
    let dir = TempDir::new().unwrap();
    let secrets = dir.path().join("secrets");
    fs::create_dir(&secrets).unwrap();
    fs::write(secrets.join("db"), "from the file\n").unwrap();
    let reference = "${file:secrets/db}";

    let absolute = format!("${{file:{}}}", secrets.join("db").display());
    let elsewhere = TempDir::new().unwrap();
    assert_eq!(expand(&elsewhere, &absolute).unwrap(), "from the file");

    for (case, config) in [
        isolated(&dir).default_value("section.value", reference),
        isolated(&dir).environment([("KELSON__SECTION__VALUE", reference)]),
        isolated(&dir).override_value("section.value", reference),
        isolated(&dir)
            .without_files()
            .override_value("section.value", reference),
        Config::new()
            .without_files()
            .directory(dir.path())
            .environment([("WHERE", "secrets")])
            .override_value("section.value", "${file:${WHERE}/db}"),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(value_of(&config).unwrap(), "from the file", "{case}");
    }

    fs::write(
        dir.path().join("kelson.toml"),
        "section.value = '${file:secrets/db}'",
    )
    .unwrap();
    assert_eq!(value_of(&isolated(&dir)).unwrap(), "from the file");
}

#[test]
fn a_relative_path_starts_at_the_current_directory_by_default() {
    // Cargo runs an integration test in its package directory.
    let config = Config::new()
        .without_files()
        .without_environment()
        .override_value("section.value", "${file:Cargo.toml}");
    assert!(
        value_of(&config)
            .unwrap()
            .contains(r#"name = "kelson-config""#)
    );
}

#[test]
fn file_contents_join_the_surrounding_text_and_stay_literal() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("user"), "app\n").unwrap();
    fs::write(dir.path().join("password"), "p${UNSET}$${file:x}}\r\n").unwrap();
    fs::write(dir.path().join("name"), "user").unwrap();

    let url = "postgres://${file:user}:${file:password}@${HOST:-localhost}/shop";
    assert_eq!(
        expand(&dir, url).unwrap(),
        "postgres://app:p${UNSET}$${file:x}}@localhost/shop"
    );
    // A path can come from another file, and a default can come from a file.
    assert_eq!(expand(&dir, "${file:${file:name}}").unwrap(), "app");
    assert_eq!(expand(&dir, "${UNSET:-${file:user}}").unwrap(), "app");
}

#[test]
fn only_one_trailing_line_ending_is_removed() {
    let dir = TempDir::new().unwrap();
    for (contents, expected) in [
        ("text", "text"),
        ("text\n", "text"),
        ("text\r\n", "text"),
        (" spaced \n", " spaced "),
        ("a\n\n", "a\n"),
        ("a\r\n\r\n", "a\r\n"),
        ("a\r", "a\r"),
        ("文", "文"),
        // A byte order mark stays part of the value.
        ("\u{feff}text", "\u{feff}text"),
    ] {
        fs::write(dir.path().join("value"), contents).unwrap();
        assert_eq!(
            expand(&dir, "${file:value}").unwrap(),
            expected,
            "{contents:?}"
        );
    }
}

#[test]
fn unreadable_empty_and_oversized_files_fail_the_load() {
    let dir = TempDir::new().unwrap();
    // Each file is named after the marker, so the redaction check covers its path.
    let path = dir.path().join(MARKER);
    let reference = format!("${{file:{MARKER}}}");
    assert_rejected(&dir, &reference, "referenced file not found");

    fs::write(&path, vec![b'a'; LIMIT_BYTES]).unwrap();
    assert_eq!(expand(&dir, &reference).unwrap().len(), LIMIT_BYTES);

    let mut ending = vec![b'a'; LIMIT_BYTES + 1];
    ending[LIMIT_BYTES] = b'\n';
    let secret_bytes = [MARKER.as_bytes(), b"\xff"].concat();
    for (bytes, reason) in [
        (&b""[..], "empty referenced file"),
        (b"\n", "empty referenced file"),
        (b"\r\n", "empty referenced file"),
        (&secret_bytes, "expected UTF-8 referenced file"),
        (&ending, "referenced file too large"),
    ] {
        fs::write(&path, bytes).unwrap();
        assert_rejected(&dir, &reference, reason);
    }

    // A directory is not a file, whether the path names it directly or through a variable.
    assert_rejected(&dir, "${file:.}", "referenced file is not a regular file");
}

#[test]
fn a_written_path_takes_no_default_or_message() {
    let dir = TempDir::new().unwrap();
    let secrets = dir.path().join("secrets");
    fs::create_dir(&secrets).unwrap();
    fs::write(secrets.join("db"), "secret").unwrap();

    for text in [
        "${file:secrets/db:-dev}",
        "${file:secrets/db:?set the password}",
        "${file::-dev}",
        "${file:${DIR}/db:-dev}",
        "${file:secrets/db:-${file:secrets/db}}",
    ] {
        assert_rejected(&dir, text, "a file reference takes no default or message");
    }

    // An inner reference keeps its own default.
    assert_eq!(
        expand(&dir, "${file:${DIR:-secrets}/db}").unwrap(),
        "secret"
    );
}

// Windows does not allow these names.
#[cfg(unix)]
#[test]
fn a_path_from_a_variable_can_hold_what_a_written_path_cannot() {
    let dir = TempDir::new().unwrap();
    for name in ["db:-dev", "db:?dev"] {
        fs::write(dir.path().join(name), name).unwrap();
        let config = isolated(&dir)
            .environment([("SECRET_PATH", name)])
            .override_value("section.value", "${file:${SECRET_PATH}}");
        assert_eq!(value_of(&config).unwrap(), name);
    }

    // The inner reference keeps `:` and `-` apart in the written path.
    assert_eq!(
        expand(&dir, "${file:db:${NOTHING:-}-dev}").unwrap(),
        "db:-dev"
    );
}

#[test]
fn every_reference_is_read_even_in_a_section_nothing_uses() {
    let dir = TempDir::new().unwrap();
    let error = isolated(&dir)
        .default_value("section.value", "used")
        .default_value("unused.password", "${file:missing}")
        .load()
        .unwrap_err();
    assert_eq!(error.key, "unused.password");
    assert_eq!(error.reason, "referenced file not found");
}

#[test]
fn a_load_keeps_the_files_it_read() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("value");
    fs::write(&path, "first").unwrap();
    let config = isolated(&dir).override_value("section.value", "${file:value}");
    let settings = config.load().unwrap();

    fs::write(&path, "second").unwrap();
    let value = settings.section::<Text>("section").unwrap().value.value;
    assert_eq!(value, "first");
    assert_eq!(value_of(&config).unwrap(), "second");
}

#[cfg(unix)]
#[test]
fn a_cached_file_does_not_make_it_a_directory() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("token"), "secret").unwrap();

    let file = "${file:token}";
    for directory in ["${file:token/}", "${file:token/.}"] {
        for text in [format!("{file}{directory}"), format!("{directory}{file}")] {
            assert_rejected(&dir, &text, "cannot read referenced file");
        }
    }
}

// The kernel returns a new UUID on each read of this file.
#[cfg(target_os = "linux")]
#[test]
fn a_load_reads_each_path_once() {
    let dir = TempDir::new().unwrap();
    let uuid = "${file:/proc/sys/kernel/random/uuid}";
    let config = isolated(&dir)
        .default_value("other.value", uuid)
        .override_value("section.value", format!("{uuid} {uuid}"));
    let settings = config.load().unwrap();

    let both = settings.section::<Text>("section").unwrap().value.value;
    let other = settings.section::<Text>("other").unwrap().value.value;
    assert_eq!(both, format!("{other} {other}"));
    assert_ne!(value_of(&config).unwrap(), both);
}

#[cfg(unix)]
#[test]
fn mounted_secrets_with_shared_permissions_and_links_are_read() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    // Kubernetes links each key through `..data` to a directory it replaces on an update.
    let dir = TempDir::new().unwrap();
    let mount = dir.path();
    let publish = |version: &str, text: &str, mode: u32| {
        let data = mount.join(version);
        fs::create_dir(&data).unwrap();
        fs::write(data.join("password"), text).unwrap();
        fs::set_permissions(data.join("password"), fs::Permissions::from_mode(mode)).unwrap();
        symlink(version, mount.join("..data_tmp")).unwrap();
        fs::rename(mount.join("..data_tmp"), mount.join("..data")).unwrap();
    };

    publish("..2026_1", "first", 0o644);
    symlink(Path::new("..data").join("password"), mount.join("password")).unwrap();

    let config = isolated(&dir).override_value("section.value", "${file:password}");
    assert_eq!(value_of(&config).unwrap(), "first");

    // Docker mounts a secret as a file that anyone can read.
    publish("..2026_2", "second", 0o444);
    assert_eq!(value_of(&config).unwrap(), "second");
}

#[cfg(unix)]
#[test]
fn a_file_without_read_permission_is_denied() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let path = dir.path().join(MARKER);
    fs::write(&path, MARKER).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    // The superuser reads the file whatever its mode says, so there is nothing to check.
    if fs::File::open(&path).is_ok() {
        return;
    }

    assert_rejected(
        &dir,
        &format!("${{file:{MARKER}}}"),
        "referenced file permission denied",
    );
}

#[cfg(unix)]
#[test]
fn a_fifo_or_a_device_fails_without_waiting() {
    // A load that waits for a writer would never finish.
    const LOAD_TIMEOUT: Duration = Duration::from_secs(10);

    let dir = TempDir::new().unwrap();
    // The standard library cannot make a FIFO, and rustix cannot on Apple systems.
    let made = Command::new("mkfifo").arg(dir.path().join(MARKER)).status();
    assert!(made.unwrap().success());

    let references = [
        format!("${{file:{MARKER}}}"),
        "${file:/dev/null}".to_owned(),
        "${file:/dev/zero}".to_owned(),
    ];
    let (send, receive) = mpsc::channel();
    let reader = thread::spawn(move || {
        for reference in &references {
            assert_rejected(&dir, reference, "referenced file is not a regular file");
        }

        send.send(()).unwrap();
    });

    let finished = receive.recv_timeout(LOAD_TIMEOUT);
    if finished == Err(mpsc::RecvTimeoutError::Timeout) {
        panic!("a load waited on a special file");
    }

    reader.join().unwrap();
}

#[cfg(windows)]
#[test]
fn a_device_is_not_read() {
    let dir = TempDir::new().unwrap();
    assert_rejected(
        &dir,
        r"${file:\\.\NUL}",
        "referenced file is not a regular file",
    );
}
