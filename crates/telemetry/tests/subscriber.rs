//! One process-wide subscriber, even when multiple workers start together.

use std::{sync::Barrier, thread};

use kelson_telemetry::{Config, Error, Handle, init};

// Repeats the race because a single pair of updates rarely hits a bad interleaving. Even this many
// rounds can miss one, so a pass does not rule it out.
const UPDATE_ROUNDS: usize = 20_000;

#[test]
fn one_installation_wins_and_concurrent_updates_replace_whole_filters() {
    let start = Barrier::new(2);
    let (first, second) = thread::scope(|scope| {
        let install = || {
            start.wait();

            init(Config::default().level("off"))
        };

        let worker = scope.spawn(install);
        let local = install();

        (local, worker.join().unwrap())
    });

    let handle = match (first, second) {
        (Ok(handle), Err(Error::AlreadyInitialized))
        | (Err(Error::AlreadyInitialized), Ok(handle)) => handle,
        results => panic!("expected exactly one installation, got {results:?}"),
    };

    assert!(!tracing::enabled!(tracing::Level::ERROR));

    let remote = handle.clone();
    for round in 0..UPDATE_ROUNDS {
        thread::scope(|scope| {
            scope.spawn(|| {
                start.wait();
                remote.set_level("db=trace").unwrap();
            });
            start.wait();
            handle.set_level("shop=error").unwrap();
        });

        let shop = tracing::enabled!(target: "shop", tracing::Level::ERROR);
        let db = tracing::enabled!(target: "db", tracing::Level::ERROR);
        let trace = tracing::enabled!(target: "db", tracing::Level::TRACE);
        assert_ne!(shop, db, "round {round}");
        assert_eq!(db, trace, "round {round}");
    }

    handle.set_level("off").unwrap();
    assert!(!tracing::enabled!(tracing::Level::ERROR));

    levels_change_immediately_through_any_clone(&handle, &remote).unwrap();
}

// Runs inside the installation test because a process has one global subscriber.
fn levels_change_immediately_through_any_clone(
    handle: &Handle,
    remote: &Handle,
) -> Result<(), Error> {
    use tracing::Level;

    handle.set_level("info")?;
    assert!(tracing::enabled!(target: "app", Level::INFO));
    assert!(!tracing::enabled!(target: "app", Level::DEBUG));

    remote.set_level("info,app=trace")?;
    assert!(tracing::enabled!(target: "app", Level::TRACE));
    assert!(!tracing::enabled!(target: "db", Level::DEBUG));

    handle.set_level("warn")?;
    assert!(tracing::enabled!(target: "app", Level::WARN));
    assert!(!tracing::enabled!(target: "app", Level::INFO));

    // The last directive for a target wins in either order.
    remote.set_level("app=trace,app=info")?;
    assert!(tracing::enabled!(target: "app", Level::INFO));
    assert!(!tracing::enabled!(target: "app", Level::DEBUG));
    assert!(!tracing::enabled!(target: "db", Level::ERROR));
    remote.set_level("app=info,app=trace")?;
    assert!(tracing::enabled!(target: "app", Level::TRACE));

    // A rejected filter leaves the previous one in force at every level.
    assert!(matches!(
        handle.set_level("off,app=loud"),
        Err(Error::InvalidLevel { directive: 2 })
    ));
    assert!(tracing::enabled!(target: "app", Level::TRACE));

    handle.set_level("error")?;
    assert!(matches!(
        remote.set_level("trace,=info"),
        Err(Error::InvalidLevel { directive: 2 })
    ));
    assert!(tracing::enabled!(target: "app", Level::ERROR));
    assert!(!tracing::enabled!(target: "app", Level::WARN));

    // A target prefix may hold letters, digits, `_`, `-`, `.`, and `:`.
    let accepted = remote.set_level("off,api_v2-http.client::db=debug");
    assert!(accepted.is_ok(), "{accepted:?}");
    assert!(tracing::enabled!(target: "api_v2-http.client::db", Level::DEBUG));
    assert!(!tracing::enabled!(target: "api", Level::ERROR));

    handle.set_level("off")?;
    assert!(!tracing::enabled!(Level::ERROR));

    Ok(())
}
