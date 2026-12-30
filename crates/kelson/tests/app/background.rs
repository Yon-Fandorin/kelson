//! Background tasks share the app's failure reporting and shutdown limits.

use std::{future, io, time::Duration};

use kelson::{App, Context, RunError, TaskError, lifecycle::Phase};
use kelson_error::{CodedError, Error};
use tokio::{sync::oneshot, time};

use crate::probe::Probe;

#[test]
fn the_main_task_and_its_workers_share_shutdown() {
    for case in [
        "spawn-success",
        "spawn-timeout",
        "spawn-budget",
        "spawn-question-mark",
        #[cfg(unix)]
        "spawn-force",
    ] {
        Probe::start(case).finish(0);
    }
}

#[test]
fn a_large_batch_of_failures_can_be_printed_and_dropped() {
    Probe::start_with("spawn-batch", |command| {
        command.env("KELSON__TELEMETRY__LEVEL", "off");
    })
    .finish(0);
}

#[test]
fn failures_name_the_task_and_allow_cleanup() {
    for (case, task, messages) in [
        ("spawn-error", "jobs", &["saving order", "disk full"][..]),
        ("spawn-late", "late", &["dropped a background task"]),
        ("spawn-panic", "jobs", &["worker panic"]),
    ] {
        let mut probe = Probe::start(case);
        probe.finish(0);

        let logs = probe.stderr();
        for message in messages {
            assert!(
                logs.lines()
                    .any(|line| line.contains(task) && line.contains(message)),
                "{message}: {logs}"
            );
        }
    }
}

pub async fn check_background(case: &str) {
    // Real signals can arrive after a paused clock has skipped the whole deadline.
    if case != "spawn-force" {
        time::pause();
    }

    let app = App::new("shop");
    match case {
        "spawn-success" => finish_all_tasks(app).await,
        "spawn-batch" => fail_batch(app).await,
        "spawn-late" => spawn_after_request(app).await,
        "spawn-error" | "spawn-panic" => fail_background_task(app, case == "spawn-panic").await,
        "spawn-timeout" | "spawn-budget" => outlast_deadlines(app, case == "spawn-budget").await,
        "spawn-question-mark" => {
            let result = app
                .run_with(|_| async {
                    save()?;

                    Ok(())
                })
                .await;

            expect_storage_error(&result.unwrap_err());
        },
        #[cfg(unix)]
        "spawn-force" => force(app).await,
        _ => unreachable!(),
    }
}

fn spawn_cleanup(cx: &Context, seconds: u64) -> oneshot::Receiver<()> {
    let (done, finished) = oneshot::channel();
    let handle = cx.lifecycle().clone();
    cx.spawn("cleanup", async move {
        handle.closed().await;
        time::sleep(Duration::from_secs(seconds)).await;
        assert_eq!(handle.phase(), Phase::Draining);
        done.send(()).unwrap();

        Ok::<_, TaskError>(())
    });

    finished
}

async fn finish_all_tasks(app: App) {
    let (send, workers) = oneshot::channel();
    app.run_with(move |cx| async move {
        let (done, finished) = oneshot::channel();
        cx.spawn("finite", async move {
            done.send(()).unwrap();

            Ok::<_, io::Error>(())
        });

        finished.await.unwrap();
        time::sleep(Duration::from_secs(1)).await;
        assert_eq!(cx.lifecycle().phase(), Phase::Ready);
        // Return immediately so the supervisor has to collect queued tasks too.
        send.send([spawn_cleanup(&cx, 2), spawn_cleanup(&cx, 3)])
            .unwrap();

        Ok(())
    })
    .await
    .unwrap();

    for mut finished in workers.await.unwrap() {
        finished.try_recv().unwrap();
    }
}

async fn fail_batch(app: App) {
    const COUNT: usize = 8192;

    let error = app
        .run_with(|cx| async move {
            for _ in 0..COUNT {
                cx.spawn("batch", async { Err("incomplete") });
            }

            Ok(())
        })
        .await
        .unwrap_err();

    assert_eq!(error.to_string().matches("incomplete").count(), COUNT);
    assert_eq!(format!("{error:?}").matches("incomplete").count(), COUNT);
}

fn expect_dropped_spawn(cx: &Context) {
    let (send, mut dropped) = oneshot::channel();
    cx.spawn("late", async move {
        send.send(()).unwrap();

        Ok::<_, TaskError>(())
    });

    assert_eq!(
        dropped.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    );
}

async fn spawn_after_request(app: App) {
    let stop = app.shutdown_handle();
    let (send, retained) = oneshot::channel();
    app.run_with(move |cx| async move {
        stop.request_shutdown();
        expect_dropped_spawn(&cx);
        send.send(cx).unwrap();

        Ok(())
    })
    .await
    .unwrap();

    expect_dropped_spawn(&retained.await.unwrap());
}

#[derive(Debug, Error)]
#[error(Internal, "storage failed", code = "order.storage")]
struct Storage(#[source] io::Error);

fn save() -> kelson_error::Result<()> {
    Err(Error::from(Storage(io::Error::other("disk full")))
        .context("writing")
        .context("saving order"))
}

fn expect_storage_error(error: &RunError) {
    let RunError::Task(error) = error else {
        panic!("{error:?}")
    };

    assert_eq!(error.to_string(), "saving order: writing");
    let storage = error.source().unwrap().downcast_ref::<Storage>().unwrap();
    assert_eq!(storage.code(), "order.storage");
    assert_eq!(storage.0.to_string(), "disk full");
}

async fn fail_background_task(app: App, panic: bool) {
    let (send, worker) = oneshot::channel();
    let (done, mut main) = oneshot::channel();
    let result = app
        .run_with(move |cx| async move {
            send.send(spawn_cleanup(&cx, 2)).unwrap();
            cx.spawn("jobs", async move {
                if panic {
                    panic!("worker panic");
                }

                save()
            });

            time::timeout(Duration::from_secs(1), cx.closed())
                .await
                .unwrap();
            time::sleep(Duration::from_secs(1)).await;
            done.send(()).unwrap();

            Err("main cleanup failed".into())
        })
        .await;

    main.try_recv().unwrap();
    worker.await.unwrap().try_recv().unwrap();
    let Err(RunError::Multiple(errors)) = result else {
        panic!("{result:?}")
    };

    let [first, RunError::Task(last)] = errors.as_slice() else {
        panic!("{errors:?}")
    };

    assert_eq!(last.to_string(), "main cleanup failed");
    if panic {
        let RunError::Join(error) = first else {
            panic!("{first:?}")
        };

        assert!(error.is_panic());
    } else {
        expect_storage_error(first);
    }
}

async fn outlast_deadlines(app: App, total: bool) {
    let app = if total {
        app.shutdown_budget(Duration::from_secs(2))
    } else {
        app
    };

    let stop = app.shutdown_handle();
    let (drop_guard, mut dropped) = oneshot::channel::<()>();
    let result = app
        .run_with(move |cx| async move {
            let handle = cx.lifecycle().clone();
            cx.spawn("cooperative", async move {
                handle.stopped().await;
                time::sleep(Duration::from_millis(500)).await;

                Ok::<_, TaskError>(())
            });

            cx.spawn("stuck", async move {
                let _guard = drop_guard;

                future::pending::<Result<(), TaskError>>().await
            });

            Ok(())
        })
        .await;

    let elapsed = time::Instant::now().into_std() - stop.requested_at().unwrap();
    let Err(RunError::Multiple(errors)) = result else {
        panic!("{result:?}")
    };

    // Each timer can round up to the next millisecond on Tokio's paused clock.
    if total {
        assert!(
            matches!(
                errors.as_slice(),
                [RunError::ShutdownDeadline, RunError::Unreaped]
            ),
            "{errors:?}"
        );
        assert!((2000..=2001).contains(&elapsed.as_millis()), "{elapsed:?}");
    } else {
        let [RunError::TimedOut, RunError::Join(error)] = errors.as_slice() else {
            panic!("{errors:?}")
        };

        assert!(error.is_cancelled());
        assert!(
            (31000..=31002).contains(&elapsed.as_millis()),
            "{elapsed:?}"
        );
        assert_eq!(
            dropped.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        );
    }
}

#[cfg(unix)]
async fn force(app: App) {
    use rustix::process::{Signal, getpid, kill_process};

    let result = app
        .run_with(|cx| async move {
            let handle = cx.lifecycle().clone();
            cx.spawn("signals", async move {
                kill_process(getpid(), Signal::TERM).unwrap();
                handle.closed().await;
                kill_process(getpid(), Signal::INT).unwrap();

                future::pending::<Result<(), TaskError>>().await
            });

            cx.closed().await;

            Ok(())
        })
        .await;

    assert!(matches!(result, Err(RunError::Forced)), "{result:?}");
}
