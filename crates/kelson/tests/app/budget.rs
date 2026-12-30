//! The shutdown budget, and shutdown waits near the last instant that Tokio's clock can
//! represent.

#[cfg(unix)]
use std::time::Instant;
use std::{fs, future, time::Duration};

use kelson::{
    App, RunError,
    config::{serde::Deserialize, validator::Validate},
    lifecycle::{Clock, Phase, SystemClock},
    telemetry,
};
use tokio::{sync::oneshot, task, time};

use crate::probe::Probe;

#[test]
fn shutdown_budget_limits_each_wait() {
    let no_wait = Some(("KELSON__LIFECYCLE__SHUTDOWN_TIMEOUT", "0s"));
    for (case, setting) in [
        ("validation-budget", None),
        ("zero", None),
        ("zero-budget", None),
        ("tie-budget", no_wait),
        ("budget-overflow", None),
        (
            "delay-budget",
            Some(("KELSON__LIFECYCLE__SHUTDOWN_DELAY", "20s")),
        ),
        ("reap-budget", no_wait),
        ("shared-budget", None),
    ] {
        Probe::start_with(case, |command| {
            command.envs(setting);
        })
        .finish(0);
    }
}

#[cfg(feature = "otlp")]
#[test]
fn the_budget_includes_the_blocking_pool_queue_for_otlp() {
    Probe::start_with("otlp-budget", |command| {
        command.env("KELSON__TELEMETRY__OTLP", "http://127.0.0.1:1");
    })
    .finish(0);
}

#[cfg(unix)]
#[test]
fn the_budget_interrupts_an_active_stderr_flush() {
    for case in ["stderr-budget", "short-stderr-budget"] {
        Probe::start_blocked(case).finish(0);
    }
}

#[cfg(unix)]
#[test]
fn a_full_stderr_queue_does_not_exhaust_the_budget() {
    for case in ["full-stderr", "late-stderr"] {
        Probe::start_blocked(case).finish(0);
    }
}

#[cfg(unix)]
#[test]
fn an_unrepresentable_shutdown_wait_cannot_block_shutdown() {
    let mut probe = Probe::start("overflow");
    probe.wait_for("ready");
    probe.send_signal("-TERM");
    probe.finish(0);
}

#[test]
fn standard_error_preserves_success_near_the_tokio_clock_limit() {
    Probe::start_with("flush-overflow", |command| {
        command.env("KELSON__LIFECYCLE__SHUTDOWN_TIMEOUT", "0s");
    })
    .finish(0);
}

pub async fn validation_budget(total: Duration) {
    use std::sync::{Mutex, mpsc};

    use kelson::config::validator::ValidationErrors;

    #[derive(Deserialize)]
    struct Gate {}

    static GATE: Mutex<Option<(oneshot::Sender<()>, mpsc::Receiver<()>)>> = Mutex::new(None);

    impl Validate for Gate {
        fn validate(&self) -> Result<(), ValidationErrors> {
            let (entered, resume) = GATE.lock().unwrap().take().unwrap();
            entered.send(()).unwrap();
            resume.recv().unwrap();

            Ok(())
        }
    }

    let (entered, validating) = oneshot::channel();
    let (release, resume) = mpsc::channel();
    *GATE.lock().unwrap() = Some((entered, resume));
    let app = App::new("shop")
        .config_section::<Gate>("shop")
        .shutdown_budget(total);
    let stop = app.shutdown_handle();
    let (worker, discarded) = oneshot::channel::<()>();
    let run = app.run_with(move |_| async move {
        worker.send(()).unwrap();
        panic!("opened after validation");
    });
    let (result, ()) = tokio::join!(run, async {
        validating.await.unwrap();
        stop.request_shutdown();
        time::advance(total).await;
    });

    assert!(
        matches!(result, Err(RunError::ShutdownDeadline)),
        "{result:?}"
    );
    release.send(()).unwrap();
    assert!(discarded.await.is_err());
    telemetry::init(telemetry::Config::default()).unwrap();
}

// Fills the standard error queue before the service task returns, so
// shutdown starts with the queue full. A `late` run leaves the flush
// almost no budget.
#[cfg(unix)]
pub async fn fill_stderr(late: bool) {
    time::pause();
    // A blocking task keeps Tokio from advancing to the deadline on its own.
    let (release, hold) = oneshot::channel();
    let guard = task::spawn_blocking(move || hold.blocking_recv());
    let total = if late {
        Duration::from_nanos(1)
    } else {
        Duration::from_millis(500)
    };

    let (finishing, finished) = oneshot::channel();
    App::new("shop")
        .shutdown_budget(total)
        .run_with(|_| async {
            // The stderr queue in kelson-telemetry holds this many events.
            const QUEUE: usize = 1024;
            // Twice the capacity fills the queue again if the writer takes an event late.
            for _ in 0..QUEUE * 2 {
                tracing::info!("queued output");
            }

            finishing.send(Instant::now()).unwrap();

            Ok(())
        })
        .await
        .unwrap();
    // A full queue rejects the flush at once. With room left, the flush would wait out its
    // one-second limit on the blocked pipe.
    let elapsed = finished.await.unwrap().elapsed();
    assert!(elapsed < Duration::from_secs(1), "took {elapsed:?}");
    release.send(()).unwrap();
    guard.await.unwrap().unwrap();
}

pub async fn check_budget(case: &str) {
    use std::sync::mpsc;

    let total = match case {
        "zero" | "zero-budget" | "tie-budget" => Duration::ZERO,
        "budget-overflow" => Duration::MAX,
        "reap-budget" | "short-stderr-budget" => Duration::from_millis(500),
        _ => Duration::from_secs(10),
    };
    let app = App::new("shop")
        .shutdown_budget(Duration::MAX)
        .shutdown_budget(total);
    let stop = app.shutdown_handle();
    let request = stop.clone();
    let (send, held) = oneshot::channel();
    let (release, hold) = mpsc::channel::<()>();
    let (notify, observer) = oneshot::channel();
    let scenario = case.to_owned();
    let start = SystemClock.now();
    let run = app.run_with(move |cx| async move {
        notify.send(cx.lifecycle().clone()).unwrap();
        match scenario.as_str() {
            "budget-overflow" => return Err("worker failed".into()),
            "zero-budget" | "tie-budget" => {
                send.send(cx.lifecycle().try_admit().unwrap()).unwrap();
            },
            "shared-budget" => {
                send.send(cx.lifecycle().try_admit().unwrap()).unwrap();
                request.request_shutdown();
                time::advance(Duration::from_secs(6)).await;
                request.request_shutdown();
                assert_eq!(request.requested_at(), Some(start));
            },
            "reap-budget" => {
                request.request_shutdown();
                future::pending::<()>().await;
            },
            "otlp-budget" => {
                #[cfg(feature = "otlp")]
                assert!(cx.meter("shop").is_some());
                let (started, occupied) = oneshot::channel();
                task::spawn_blocking(move || {
                    started.send(()).unwrap();
                    let _ = hold.recv();
                });
                occupied.await.unwrap();
            },
            "stderr-budget" | "short-stderr-budget" => tracing::info!("blocked output"),
            "zero" | "delay-budget" => {},
            _ => unreachable!(),
        }

        Ok(())
    });

    let (result, lifecycle) = tokio::join!(run, async {
        let lifecycle = observer.await.unwrap();
        lifecycle.stopped().await;
        if matches!(
            case,
            "otlp-budget" | "stderr-budget" | "short-stderr-budget"
        ) {
            time::advance(total).await;
        }

        lifecycle
    });

    drop(release);
    assert_eq!(stop.requested_at(), Some(start));
    assert_eq!(lifecycle.phase(), Phase::Stopped);
    match case {
        "zero" => result.unwrap(),
        "tie-budget" => assert!(matches!(result, Err(RunError::TimedOut)), "{result:?}"),
        "budget-overflow" => {
            let Err(RunError::Multiple(errors)) = result else {
                panic!("expected task and clock errors: {result:?}");
            };
            assert!(
                matches!(errors.as_slice(), [RunError::Task(_), RunError::Clock(_)]),
                "{errors:?}"
            );
        },
        "reap-budget" => {
            let Err(RunError::Multiple(errors)) = result else {
                panic!("expected timeout, budget and unreaped errors: {result:?}");
            };
            assert!(
                matches!(
                    errors.as_slice(),
                    [
                        RunError::TimedOut,
                        RunError::ShutdownDeadline,
                        RunError::Unreaped
                    ]
                ),
                "{errors:?}"
            );
        },
        _ => assert!(
            matches!(result, Err(RunError::ShutdownDeadline)),
            "{result:?}"
        ),
    }

    if case == "shared-budget" {
        held.await.unwrap().cancelled().await;
    }

    if total != Duration::MAX {
        assert_eq!(SystemClock.now() - start, total);
    }
}

// Runs an app with Tokio's clock advanced almost to the last instant it can
// represent.
pub async fn near_clock_limit(case: &str) {
    time::pause();
    let start = time::Instant::now();
    let mut end = start;
    let mut step = Duration::MAX;
    while !step.is_zero() {
        if let Some(next) = end.checked_add(step) {
            end = next;
        }

        step /= 2;
    }

    if case == "flush-overflow" {
        // A one-second deadline fits, but rounding it up to a Tokio tick can overflow.
        time::advance((end - start) - Duration::from_micros(1_000_500)).await;
        App::new("shop")
            .run_with(|_| async { Ok(()) })
            .await
            .unwrap();

        return;
    }

    time::advance(end - start).await;
    let result = App::new("shop")
        .run_with(|_cx| async {
            fs::write("ready", []).unwrap();
            future::pending().await
        })
        .await;
    let Err(RunError::Multiple(errors)) = result else {
        panic!("expected a failed drain and failed cleanup: {result:?}");
    };

    assert!(
        matches!(
            errors.as_slice(),
            [RunError::Clock(_), .., RunError::Unreaped]
        ),
        "{errors:?}"
    );
}
