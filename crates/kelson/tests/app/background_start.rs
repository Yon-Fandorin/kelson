//! Supervises background tasks started during `App::run_prepared` before readiness.

use std::{future, time::Duration};

use kelson::{App, RunError, TaskError, lifecycle::Phase};
use tokio::{sync::oneshot, time};

use crate::probe::Probe;

#[test]
fn tasks_started_before_readiness_are_supervised() {
    for case in [
        "spawn-ready",
        "spawn-prepare-error",
        "spawn-stop",
        "spawn-early-error",
        "spawn-cleanup-order",
        "spawn-stop-stuck",
    ] {
        Probe::start(case).finish(0);
    }
}

pub async fn check_background_start(case: &str) {
    time::pause();

    let app = App::new("shop");
    match case {
        "spawn-cleanup-order" => cleanup_order(app).await,
        "spawn-stop-stuck" => stuck_preparation(app).await,
        _ => preparation(app, case).await,
    }
}

async fn cleanup_order(app: App) {
    let stop = app.shutdown_handle();
    let result = app
        .shutdown_budget(Duration::from_millis(500))
        .run_prepared(
            move |cx| async move {
                cx.spawn("stuck", future::pending::<Result<(), TaskError>>());
                let handle = cx.lifecycle().clone();
                cx.spawn("cleanup", async move {
                    handle.closed().await;

                    Err("cleanup failed")
                });

                stop.request_shutdown();
                cx.closed().await;

                Ok(())
            },
            |_, ()| async { panic!("ran after shutdown") },
        )
        .await;

    let Err(RunError::Multiple(errors)) = result else {
        panic!("{result:?}")
    };

    let [
        RunError::Task(cause),
        RunError::ShutdownDeadline,
        RunError::Unreaped,
    ] = errors.as_slice()
    else {
        panic!("{errors:?}")
    };
    assert_eq!(cause.to_string(), "cleanup failed");
}

async fn stuck_preparation(app: App) {
    let stop = app.shutdown_handle();
    let result = app
        .run_prepared(
            move |cx| async move {
                cx.spawn("stuck", future::pending::<Result<(), TaskError>>());
                stop.request_shutdown();

                future::pending::<Result<(), TaskError>>().await
            },
            |_, ()| async { panic!("ran after shutdown") },
        )
        .await;

    // Aborting preparation is expected. Aborting a background task is a failure.
    let Err(RunError::Join(error)) = result else {
        panic!("{result:?}")
    };

    assert!(error.is_cancelled());
}

async fn preparation(app: App, case: &str) {
    let stop = app.shutdown_handle();
    let ready = case == "spawn-ready";
    let fail = case == "spawn-prepare-error";
    let interrupt = case == "spawn-stop";
    let (send, mut finished) = oneshot::channel();
    let result = app
        .run_prepared(
            move |cx| async move {
                let (notify, started) = oneshot::channel();
                let handle = cx.lifecycle().clone();
                cx.spawn("prepare", async move {
                    assert_eq!(handle.phase(), Phase::Starting);
                    notify.send(()).unwrap();
                    handle.closed().await;
                    time::sleep(Duration::from_millis(if ready { 2000 } else { 200 })).await;
                    assert_eq!(handle.phase(), Phase::Draining);
                    send.send(()).unwrap();

                    Ok::<_, TaskError>(())
                });

                started.await.unwrap();
                if fail {
                    return Err("prepare failed".into());
                }

                if !ready {
                    if interrupt {
                        stop.request_shutdown();
                    } else {
                        cx.spawn("early", async { Err("early failure") });
                    }

                    time::timeout(Duration::from_secs(1), cx.closed())
                        .await
                        .unwrap();
                }

                Ok(())
            },
            move |cx, ()| async move {
                assert!(ready);
                cx.spawn("running", async { Err("run failure") });
                time::timeout(Duration::from_secs(1), cx.closed())
                    .await
                    .unwrap();

                Ok(())
            },
        )
        .await;

    finished.try_recv().unwrap();
    if interrupt {
        result.unwrap();
    } else {
        let Err(RunError::Task(error)) = result else {
            panic!("{result:?}")
        };

        let expected = if ready {
            "run failure"
        } else if fail {
            "prepare failed"
        } else {
            "early failure"
        };

        assert_eq!(error.to_string(), expected);
    }
}
