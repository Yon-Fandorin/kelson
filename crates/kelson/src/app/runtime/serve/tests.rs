//! Tests startup and shutdown ordering, including when settings are dropped.

use std::{
    future, panic,
    sync::atomic::{AtomicBool, Ordering},
    task::{Context, Waker},
    time::Duration,
};

use kelson_config::validator::Validate;
use kelson_lifecycle::TimeOverflow;
use serde::Deserialize;
use tokio::{sync::oneshot, time};

use super::{
    super::{
        fixture::{in_child_process, inputs},
        startup::install,
    },
    serve,
};
use crate::{RunError, StartupError, shutdown::Control};

#[tokio::test]
async fn a_request_first_seen_by_install_reports_deadline_overflow_once() {
    let mut control = Control::new();
    control.total = Some(Duration::MAX);
    let (report, early) = oneshot::channel();
    let startup = async {
        // `serve` has already polled the shutdown request on this turn.
        control.handle.request_shutdown();

        install(inputs(), &control.handle).await
    };

    let result = serve(&control, startup, None, report).await;
    assert!(
        matches!(result, Err(RunError::Clock(TimeOverflow))),
        "{result:?}"
    );
    assert!(early.await.is_err());
}

#[tokio::test]
async fn run_drops_settings_after_flushing_output() {
    static FLUSHED: AtomicBool = AtomicBool::new(false);

    struct SettingsDropped {
        after_flush: bool,
    }

    #[derive(Deserialize, Validate)]
    #[validate(crate = "kelson_config::validator")]
    struct Settings {
        #[serde(rename = "enabled")]
        _enabled: bool,
    }

    impl Drop for Settings {
        fn drop(&mut self) {
            panic::panic_any(SettingsDropped {
                after_flush: FLUSHED.load(Ordering::SeqCst),
            });
        }
    }

    if !in_child_process() {
        return;
    }

    let mut inputs = inputs();
    inputs.registry.register::<Settings>("shop".to_owned());
    inputs.config = inputs.config.default_value("shop.enabled", true);
    #[cfg(feature = "otlp")]
    {
        inputs.config = inputs
            .config
            .default_value("telemetry.otlp", "http://127.0.0.1:1");
    }

    let mut control = Control::new();
    control.after_flush = Some(|| FLUSHED.store(true, Ordering::SeqCst));
    let installed = install(inputs, &control.handle).await.unwrap().unwrap();
    #[cfg(feature = "otlp")]
    let handle = {
        let handle = installed.1.clone();
        assert!(handle.meter("shop").is_some());

        handle
    };

    let (report, _early) = oneshot::channel();
    let (observe, requested) = oneshot::channel();
    let supervisor = tokio::spawn(async move {
        let startup = future::ready(Ok(Some(installed)));
        let service = serve(&control, startup, None, report);
        tokio::pin!(service);

        // Poll the installed service into its shutdown wait before requesting shutdown.
        assert!(
            service
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        // A panic here would drop the settings while unwinding and abort the process.
        observe.send(control.handle.requested_at()).unwrap();
        control.handle.request_shutdown();

        service.await
    });
    let completion = async { supervisor.await.map_err(RunError::Join)? };
    let result = time::timeout(Duration::from_secs(15), completion)
        .await
        .expect("supervisor did not finish shutting down");

    let Err(RunError::Join(error)) = result else {
        panic!("expected settings to panic during drop: {result:?}");
    };

    let payload = error.into_panic();
    let dropped = payload.downcast_ref::<SettingsDropped>().unwrap();
    assert!(
        dropped.after_flush,
        "settings dropped before output was flushed"
    );
    #[cfg(feature = "otlp")]
    assert!(handle.meter("shop").is_none());
    assert_eq!(
        requested.await.unwrap(),
        None,
        "shut down without a request"
    );
}

#[tokio::test]
async fn startup_failure_and_deadline_overflow_follow_observation_order() {
    for request_first in [true, false] {
        let mut control = Control::new();
        control.total = Some(Duration::MAX);
        let (report, early) = oneshot::channel();
        if request_first {
            control.handle.request_shutdown();
        }

        let startup = async {
            if !request_first {
                // `serve` has already polled the shutdown request on this turn.
                control.handle.request_shutdown();
            }

            Err(RunError::Startup(StartupError::Registration("app".into())))
        };

        let result = serve(&control, startup, None, report).await;
        let Err(RunError::Multiple(errors)) = result else {
            panic!("expected both errors: {result:?}");
        };

        let [first, second] = errors.as_slice() else {
            panic!("expected two errors: {errors:?}");
        };
        let (clock, startup) = if request_first {
            (first, second)
        } else {
            (second, first)
        };

        assert!(matches!(clock, RunError::Clock(TimeOverflow)), "{clock:?}");
        assert!(matches!(startup, RunError::Startup(_)), "{startup:?}");
        assert!(early.await.is_err());
    }
}
