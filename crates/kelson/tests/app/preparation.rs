//! Preparation before readiness: its place after validation, admission, the handoff of
//! resources and interruption.

use std::{future, time::Duration};

use kelson::{
    App, RunError, ShutdownHandle, StartupError, TaskError,
    lifecycle::{Clock, Phase, SystemClock},
};
use tokio::sync::oneshot;

use crate::{fixtures::Shop, probe::Probe};

#[tokio::test(start_paused = true)]
async fn validation_failure_skips_preparation_and_run() {
    for (orders, key, reason) in [
        (None, "shop", "missing section"),
        (Some(0), "shop.orders", "outside the allowed range"),
    ] {
        let result = App::new("shop")
            .config_section::<Shop>("shop")
            .configure(|config| {
                let config = config.without_files().without_environment();

                match orders {
                    Some(orders) => config.override_value("shop.orders", orders),
                    None => config,
                }
            })
            .run_prepared::<(), _, _, _, _>(
                |_| async { panic!("prepared before validation") },
                |_, ()| async { panic!("ran before validation") },
            )
            .await;
        let Err(RunError::Startup(StartupError::Config(error))) = result else {
            panic!("expected a configuration error for {key}: {result:?}");
        };
        assert_eq!((error.key.as_str(), error.reason), (key, reason));
    }
}

#[test]
fn preparation_controls_admission_and_resource_handoff() {
    let delay = Some(("KELSON__LIFECYCLE__SHUTDOWN_DELAY", "20s"));
    for (case, setting) in [
        ("prepare-shared", None),
        #[cfg(feature = "otlp")]
        (
            "prepare-shared-otlp",
            Some(("KELSON__TELEMETRY__OTLP", "http://127.0.0.1:1")),
        ),
        ("prepare-ready-request", None),
        ("prepare-stop", delay),
        ("prepare-drop", None),
        ("prepare-abort", delay),
        ("prepare-short", None),
        ("prepare-zero", None),
        ("prepare-error", None),
        ("prepare-stop-error", None),
        ("prepare-panic", None),
        ("prepare-run-error", None),
        ("prepare-run-panic", None),
    ] {
        Probe::start_with(case, |command| {
            command.envs(setting);
        })
        .finish(0);
    }
}

pub async fn check_preparation(case: &str) {
    use std::{num::NonZeroUsize, ptr};

    use kelson::lifecycle::AdmitError;

    let app = App::new("shop").config_section::<Shop>("shop");
    let stop = app.shutdown_handle();
    let request = stop.clone();
    let start = SystemClock.now();

    let result = match case {
        "prepare-shared" | "prepare-shared-otlp" => {
            #[cfg(feature = "otlp")]
            let has_meter = case == "prepare-shared-otlp";
            #[cfg(feature = "otlp")]
            let (sender, receiver) = oneshot::channel();

            let run = app.run_prepared(
                move |cx| async move {
                    assert_eq!(cx.lifecycle().phase(), Phase::Starting);
                    assert_eq!(cx.config::<Shop>().unwrap().orders, 42);
                    assert!(cx.lifecycle().try_admit().is_none());
                    #[cfg(feature = "otlp")]
                    assert_eq!(cx.meter("shop").is_some(), has_meter);
                    let limit = cx.lifecycle().limited(NonZeroUsize::MIN);
                    assert_eq!(limit.try_admit().unwrap_err(), AdmitError::Inactive);

                    Ok((cx, limit))
                },
                move |cx, (prepared, limit)| async move {
                    assert!(ptr::eq(
                        prepared.config::<Shop>().unwrap(),
                        cx.config::<Shop>().unwrap()
                    ));
                    assert_eq!(prepared.lifecycle().phase(), Phase::Ready);
                    assert_eq!(cx.lifecycle().phase(), Phase::Ready);
                    #[cfg(feature = "otlp")]
                    assert_eq!(cx.meter("shop").is_some(), has_meter);
                    assert!(limit.try_admit().is_ok());
                    #[cfg(feature = "otlp")]
                    sender.send(prepared).unwrap();

                    Ok(())
                },
            );
            let result = run.await;

            #[cfg(feature = "otlp")]
            if result.is_ok() {
                let retained = receiver.await.unwrap();
                assert!(retained.meter("shop").is_none());
            }

            result
        },
        "prepare-ready-request" => return request_on_ready(app).await,
        "prepare-drop" => {
            let (sent, started) = oneshot::channel();
            let run = app.run_prepared(
                move |cx| async move {
                    sent.send(cx.lifecycle().clone()).unwrap();
                    cx.closed().await;

                    Ok(())
                },
                |_, ()| async { panic!("ran after caller dropped") },
            );
            let handle = tokio::select! {
                result = run => panic!("unexpected return: {result:?}"),
                handle = started => handle.unwrap(),
            };
            assert_eq!(stop.requested_at(), Some(start));
            handle.stopped().await;

            return;
        },
        "prepare-stop" | "prepare-abort" | "prepare-short" | "prepare-zero" => {
            return interrupt_preparation(app, case).await;
        },
        "prepare-error" | "prepare-stop-error" => {
            let interrupt = case == "prepare-stop-error";
            app.run_prepared(
                move |cx| async move {
                    if interrupt {
                        request.request_shutdown();
                        cx.closed().await;
                    }

                    Err("preparation failed".into())
                },
                |_, ()| async { panic!("ran after failure") },
            )
            .await
        },
        "prepare-panic" => {
            app.run_prepared(
                |_| -> future::Ready<Result<(), TaskError>> { panic!("prepare callback") },
                |_, ()| async { panic!("ran after panic") },
            )
            .await
        },
        "prepare-run-error" => {
            app.run_prepared(
                |_| async { Ok(()) },
                |_, ()| async { Err("service failed".into()) },
            )
            .await
        },
        "prepare-run-panic" => {
            app.run_prepared(
                |_| async { Ok(()) },
                |_, ()| -> future::Ready<Result<(), TaskError>> { panic!("run callback") },
            )
            .await
        },
        _ => unreachable!(),
    };

    assert_eq!(stop.requested_at(), Some(start));
    match case {
        "prepare-shared" | "prepare-shared-otlp" => result.unwrap(),
        "prepare-panic" | "prepare-run-panic" => {
            let Err(RunError::Join(error)) = result else {
                panic!("expected a callback panic: {result:?}");
            };
            assert!(error.is_panic());
        },
        _ => assert!(matches!(result, Err(RunError::Task(_))), "{result:?}"),
    }
}

async fn request_on_ready(app: App) {
    use std::{
        sync::Arc,
        task::{Context, Wake, Waker},
    };

    struct Observer(ShutdownHandle);

    impl Wake for Observer {
        fn wake(self: Arc<Self>) {
            self.0.request_shutdown();
        }
    }

    let stop = app.shutdown_handle();
    let observer = Waker::from(Arc::new(Observer(stop.clone())));
    let (ran, phase) = oneshot::channel();
    app.run_prepared(
        move |cx| async move {
            let mut started = Box::pin(async move { cx.lifecycle().started().await });
            assert!(
                started
                    .as_mut()
                    .poll(&mut Context::from_waker(&observer))
                    .is_pending()
            );

            Ok(started)
        },
        move |cx, started| async move {
            assert!(stop.requested_at().is_some());
            started.await;
            cx.closed().await;
            ran.send(cx.lifecycle().phase()).unwrap();

            Ok(())
        },
    )
    .await
    .unwrap();

    assert_eq!(phase.await.unwrap(), Phase::Draining);
}

async fn interrupt_preparation(app: App, case: &str) {
    struct Resource(Option<oneshot::Sender<()>>);

    impl Drop for Resource {
        fn drop(&mut self) {
            self.0.take().unwrap().send(()).unwrap();
        }
    }

    // The supervisor asked for the abort, so a panic while `run` is discarded changes nothing.
    struct Unused(bool);

    impl Drop for Unused {
        fn drop(&mut self) {
            if self.0 {
                panic!("discarded run");
            }
        }
    }

    let unused = Unused(case == "prepare-abort");
    let short = Duration::from_millis(500);
    let app = match case {
        "prepare-zero" => app.shutdown_budget(Duration::ZERO),
        "prepare-short" => app.shutdown_budget(short),
        _ => app,
    };
    let cooperative = case == "prepare-stop";
    let stop = app.shutdown_handle();
    let request = stop.clone();
    let (send, observe) = oneshot::channel();
    let (release, released) = oneshot::channel();
    let result = app
        .run_prepared(
            move |cx| async move {
                let resource = Resource(Some(release));
                send.send(cx.lifecycle().clone()).unwrap();
                request.request_shutdown();
                cx.closed().await;
                assert_eq!(cx.lifecycle().phase(), Phase::Draining);
                assert_eq!(request.requested_at(), Some(SystemClock.now()));
                if !cooperative {
                    cx.stopped().await;
                    panic!("controller stopped before preparation was aborted");
                }

                Ok(resource)
            },
            move |_, _| {
                drop(unused);

                async { panic!("ran after shutdown") }
            },
        )
        .await;
    let elapsed = SystemClock.now() - stop.requested_at().unwrap();
    assert_eq!(observe.await.unwrap().phase(), Phase::Stopped);
    released.await.unwrap();

    // Tokio rounds a paused timer up to the next millisecond.
    let tick = Duration::from_millis(1);
    match case {
        "prepare-zero" | "prepare-short" => {
            let Err(RunError::Multiple(errors)) = result else {
                panic!("expected a deadline and an unconfirmed abort: {result:?}");
            };
            assert!(
                matches!(
                    errors.as_slice(),
                    [RunError::ShutdownDeadline, RunError::Unreaped]
                ),
                "{errors:?}"
            );
            if case == "prepare-zero" {
                assert!(elapsed.is_zero());
            } else {
                assert!((short..=short + tick).contains(&elapsed));
            }
        },
        "prepare-abort" => {
            result.unwrap();
            let grace = Duration::from_secs(1);
            assert!((grace..=grace + tick).contains(&elapsed));
        },
        _ => {
            result.unwrap();
            assert!(elapsed.is_zero());
        },
    }
}
