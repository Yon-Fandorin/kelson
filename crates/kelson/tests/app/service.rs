//! Checks startup, service execution and shutdown in the child process.

use std::{fs, future, process};

use kelson::{App, RunError, lifecycle::Phase, telemetry};
use tokio::{task, time};

use crate::fixtures::{Shop, warnings};

pub async fn check_service(case: &str) {
    if case == "drain" {
        // Keep the delay open until the worker stops yielding and awaits closed().
        time::pause();
    }

    let scenario = case.to_owned();
    let app = App::new("fallback");
    let stop = app.shutdown_handle();
    let request = stop.clone();
    let result = app
        .config_section::<Shop>("shop")
        .run_with(move |cx| async move {
            assert_eq!(cx.name(), "orders");
            assert_eq!(cx.config::<Shop>().unwrap().orders, 42);
            assert!(cx.config::<u32>().is_err());
            assert_eq!(
                warnings(&cx),
                [("unknown", "unknown section"), ("shop.typo", "unknown key")]
            );
            assert_eq!(cx.lifecycle().phase(), Phase::Ready);
            fs::write("ready", []).unwrap();

            match scenario.as_str() {
                "finish" => return Ok(()),
                "fail" => return Err("worker failed".into()),
                "panic" => panic!("worker panic"),
                "drain" => {
                    while cx.lifecycle().phase() == Phase::Ready {
                        task::yield_now().await;
                    }

                    assert_eq!(cx.lifecycle().phase(), Phase::Draining);
                    assert!(cx.lifecycle().try_admit().is_some());
                    fs::write("delaying", []).unwrap();
                },
                "cleanup-fail" => request.request_shutdown(),
                _ => {},
            }

            cx.closed().await;
            assert!(cx.lifecycle().try_admit().is_none());
            fs::write("closed", []).unwrap();
            if scenario == "timeout" {
                cx.stopped().await;
                fs::write("cancelled", []).unwrap();
            }

            if matches!(scenario.as_str(), "force" | "abort") {
                future::pending::<()>().await;
            }

            if scenario == "cleanup-fail" {
                return Err("cleanup failed".into());
            }

            Ok(())
        })
        .await;

    let first = stop.requested_at().unwrap();
    stop.request_shutdown();
    assert_eq!(stop.requested_at(), Some(first));
    match case {
        "fail" => assert!(matches!(result, Err(RunError::Task(_))), "{result:?}"),
        "cleanup-fail" => {
            let Err(RunError::Task(error)) = result else {
                panic!("expected the cleanup error: {result:?}");
            };
            assert_eq!(error.to_string(), "cleanup failed");
        },
        "panic" => {
            let Err(RunError::Join(error)) = result else {
                panic!("expected worker panic: {result:?}");
            };
            let payload = error.into_panic();
            assert_eq!(payload.downcast_ref::<&str>(), Some(&"worker panic"));
        },
        "abort" => {
            let Err(RunError::Multiple(errors)) = result else {
                panic!("expected timeout and abort: {result:?}");
            };
            let [RunError::TimedOut, RunError::Join(error)] = errors.as_slice() else {
                panic!("expected timeout and cancellation: {errors:?}");
            };
            assert!(error.is_cancelled(), "{error:?}");
        },
        "timeout" => assert!(matches!(result, Err(RunError::TimedOut)), "{result:?}"),
        "force" if matches!(result, Err(RunError::Forced)) => process::exit(130),
        "finish" | "drain" => result.unwrap(),
        other => panic!("unexpected {other} result: {result:?}"),
    }

    assert!(matches!(
        telemetry::init(telemetry::Config::default()),
        Err(telemetry::Error::AlreadyInitialized)
    ));
}
