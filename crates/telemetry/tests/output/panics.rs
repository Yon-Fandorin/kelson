//! A field that panics while an event is formatted.

use std::{
    env, fmt, fs, io, panic,
    path::Path,
    process::{Command, Stdio},
};

use kelson_telemetry::{Config, Error, Format, init};
use serde_json::Value;
use tempfile::TempDir;

use super::{
    probe::PROBE,
    support::{self, LIMIT},
};

#[test]
fn a_panicking_field_drops_only_its_own_event() {
    // Each output format needs its own global subscriber.
    if let Ok(case) = env::var(PROBE)
        && Path::new("telemetry-probe").is_file()
    {
        emit_around_a_panic(&case).unwrap();
        fs::File::create_new("complete").unwrap();

        return;
    }

    let text = capture_panic("panic-pretty").unwrap();
    assert!(text.contains("before the panic"), "{text}");
    assert!(text.contains("after the panic"), "{text}");
    assert!(!text.contains("broken"), "{text}");

    let text = capture_panic("panic-json").unwrap();
    let messages: Vec<_> = text
        .lines()
        .map(|line| {
            let event: Value = serde_json::from_str(line).expect(line);
            event["fields"]["message"].clone()
        })
        .collect();
    assert_eq!(
        messages,
        [
            "before the panic",
            "after the panic",
            "logs while formatting"
        ]
    );
}

struct PanickingField;

impl fmt::Debug for PanickingField {
    fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
        panic!("formatting failed");
    }
}

struct LoggingField;

impl fmt::Debug for LoggingField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        tracing::info!("nested in an event field");

        f.write_str("logged")
    }
}

fn emit_around_a_panic(case: &str) -> Result<(), Error> {
    let format = match case {
        "panic-pretty" => Format::Pretty,
        "panic-json" => Format::Json,
        other => panic!("unknown probe {other}"),
    };

    let handle = init(Config::default().format(format))?;
    // The panic message would otherwise share standard error with the events.
    panic::set_hook(Box::new(|_| {}));

    tracing::info!("before the panic");
    let failed = panic::catch_unwind(|| tracing::info!(value = ?PanickingField, "broken"));
    // The default hook reports a failed assertion below.
    drop(panic::take_hook());
    assert!(failed.is_err());
    tracing::info!("after the panic");
    tracing::info!(value = ?LoggingField, "logs while formatting");
    assert!(handle.flush_stderr(LIMIT));

    Ok(())
}

fn capture_panic(case: &str) -> io::Result<String> {
    let dir = TempDir::new()?;
    fs::File::create_new(dir.path().join("telemetry-probe"))?;

    let mut command = Command::new(env::current_exe()?);
    command
        .args([
            "--exact",
            "panics::a_panicking_field_drops_only_its_own_event",
            "--nocapture",
        ])
        .env(PROBE, case)
        .stdout(Stdio::null());

    Ok(support::run(&mut command, dir.path(), case, || false))
}
