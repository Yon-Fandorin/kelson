//! Startup and task outcomes: what a run returns for each way the service or its startup ends.

use std::{any, time::Duration};

use kelson::{
    App, RunError, StartupError,
    lifecycle::{Clock, Phase, SystemClock},
    telemetry,
};
use tokio::{sync::oneshot, time};

use crate::probe::Probe;

#[test]
fn startup_and_task_outcomes() {
    for (case, setting) in [
        (
            "retain",
            Some(("KELSON__LIFECYCLE__SHUTDOWN_TIMEOUT", "0s")),
        ),
        (
            "multiple",
            Some(("KELSON__LIFECYCLE__SHUTDOWN_DELAY", "18446744073709551615s")),
        ),
        ("unregistered", None),
        ("invalid", Some(("KELSON__TELEMETRY__LEVEL", "sensitive"))),
        ("invalid-telemetry", None),
        ("occupied", None),
        ("endpoint", Some(("KELSON__TELEMETRY__OTLP", "sensitive"))),
        ("idle", None),
        ("drop", None),
        ("finish", None),
        ("fail", None),
        ("cleanup-fail", None),
        ("panic", None),
        ("default-timeout", None),
        #[cfg(feature = "otlp")]
        (
            "export-fail",
            Some(("KELSON__TELEMETRY__OTLP", "http://127.0.0.1:1")),
        ),
    ] {
        Probe::start_with(case, |command| {
            command.envs(setting);
        })
        .finish(0);
    }
}

// Keeps the context after the run returns and observes the stopped service.
pub async fn check_retained_context() {
    let (sender, receiver) = oneshot::channel();
    App::new("shop")
        .run_with(move |cx| async move {
            sender.send(cx).unwrap();

            Ok(())
        })
        .await
        .unwrap();

    let retained = receiver.await.unwrap();
    assert_eq!(retained.lifecycle().phase(), Phase::Stopped);
    retained.stopped().await;
}

// Expects the task's error followed by a clock error.
pub async fn check_multiple() {
    let result = App::new("shop")
        .run_with(|_| async { Err("worker failed".into()) })
        .await;
    let Err(RunError::Multiple(errors)) = result else {
        panic!("expected a task error and a clock error: {result:?}");
    };

    assert!(
        matches!(errors.as_slice(), [RunError::Task(_), RunError::Clock(_)]),
        "{errors:?}"
    );
}

// Expects a task that asks for an unregistered section to fail with the name of the type.
pub async fn check_unregistered() {
    struct Unregistered;

    let result = App::new("shop")
        .run_with(|cx| async move {
            cx.config::<Unregistered>()?;

            Ok(())
        })
        .await;
    let Err(error @ RunError::Task(_)) = result else {
        panic!("expected a task error: {result:?}");
    };

    let name = any::type_name::<Unregistered>();
    assert_eq!(
        error.to_string(),
        format!("application task failed: no configuration section is registered for {name}")
    );
    // A `main` that returns the result of the run prints its `Debug` output.
    assert!(format!("{error:?}").contains(name), "{error:?}");
}

// Expects startup to fail when telemetry is already installed.
pub async fn check_occupied() {
    let current = telemetry::init(telemetry::Config::default()).unwrap();
    let result = App::new("shop").run().await;
    assert!(
        matches!(
            result,
            Err(RunError::Startup(StartupError::Telemetry(
                telemetry::Error::AlreadyInitialized
            )))
        ),
        "{result:?}"
    );
    current.set_level("off").unwrap();
}

// Drops the run future once the service is ready and expects the service
// to stop.
pub async fn check_drop() {
    let (ready, started) = oneshot::channel();
    let (finished, stopped) = oneshot::channel();
    time::pause();
    let app = App::new("shop");
    let stop = app.shutdown_handle();
    {
        let app = app.run_with(move |cx| async move {
            ready.send(()).unwrap();
            cx.closed().await;
            finished.send(()).unwrap();

            Ok(())
        });
        tokio::select! {
            result = app => panic!("unexpected return: {result:?}"),
            signal = started => signal.unwrap(),
        }
    }

    assert_eq!(stop.requested_at(), Some(SystemClock.now()));
    stopped.await.unwrap();
}

// Expects an app without a service task to keep running until a shutdown request.
pub async fn check_idle() {
    // This wait runs on real time. A paused clock can jump past it while the thread that flushes
    // standard error is still working, which hides an early return. The wait also outlasts the one
    // second that a shutdown allows for that flush.
    const WAIT: Duration = Duration::from_secs(2);

    let app = App::new("shop");
    let stop = app.shutdown_handle();
    let run = app.run();
    tokio::pin!(run);
    let early = time::timeout(WAIT, &mut run).await;
    assert!(
        early.is_err(),
        "returned without a shutdown request: {early:?}"
    );
    // A shutdown that started by itself can still be flushing its output.
    assert_eq!(stop.requested_at(), None, "shut down without a request");
    stop.request_shutdown();
    run.await.unwrap();
}

// Expects the drain to wait 30 seconds for a permit when no timeout is configured.
pub async fn check_default_timeout() {
    time::pause();
    let app = App::new("shop");
    let stop = app.shutdown_handle();
    let request = stop.clone();
    let (send, cancelled) = oneshot::channel();
    let result = app
        .run_with(move |cx| async move {
            request.request_shutdown();
            cx.stopped().await;
            send.send(SystemClock.now()).unwrap();

            Ok(())
        })
        .await;

    assert!(matches!(result, Err(RunError::TimedOut)), "{result:?}");
    let waited = cancelled.await.unwrap() - stop.requested_at().unwrap();
    let timeout = Duration::from_secs(30);
    // Tokio rounds a paused timer up to the next millisecond.
    assert!(
        (timeout..=timeout + Duration::from_millis(1)).contains(&waited),
        "{waited:?}"
    );
}
