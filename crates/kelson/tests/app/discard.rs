//! Callbacks and values that a run drops without using them, and panics raised while it drops
//! them.

#[cfg(unix)]
use std::{fs, path::Path};
use std::{future, io, net::TcpListener, time::Duration};

#[cfg(unix)]
use kelson::config::{serde::Deserialize, validator::Validate};
use kelson::{App, RunError, StartupError, TaskError};
use tokio::{sync::oneshot, time};

use crate::{
    fixtures::Shop,
    probe::{LIMIT, Probe},
};

struct PanicOnDrop(Option<oneshot::Sender<()>>);

impl Drop for PanicOnDrop {
    fn drop(&mut self) {
        self.0.take().unwrap().send(()).unwrap();
        panic!("discarded preparation");
    }
}

#[tokio::test(start_paused = true)]
async fn drop_panics_of_both_callbacks_before_the_first_poll_preserve_success() {
    let app = App::new("shop").config_section::<Shop>("app");
    app.shutdown_handle().request_shutdown();
    let (send_prepare, mut prepare_dropped) = oneshot::channel();
    let (send_run, mut run_dropped) = oneshot::channel();
    let prepare_capture = PanicOnDrop(Some(send_prepare));
    let run_capture = PanicOnDrop(Some(send_run));
    app.run_prepared(
        move |_| {
            drop(prepare_capture);

            future::ready(Ok(()))
        },
        move |_, ()| {
            drop(run_capture);

            future::ready(Ok(()))
        },
    )
    .await
    .unwrap();

    prepare_dropped.try_recv().unwrap();
    run_dropped.try_recv().unwrap();
}

#[tokio::test]
async fn shutdown_before_first_poll_contains_the_unused_workers_drop_panic() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    struct UnusedWorker(Arc<AtomicUsize>);

    impl Drop for UnusedWorker {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
            panic!("unused worker dropped");
        }
    }

    let app = App::new("shop");
    let handle = app.shutdown_handle();
    let calls = Arc::new(AtomicBool::new(false));
    let drops = Arc::new(AtomicUsize::new(0));
    let capture = UnusedWorker(drops.clone());
    let called = calls.clone();
    let run = app.run_with(move |_| {
        called.store(true, Ordering::SeqCst);
        drop(capture);
        async { Ok(()) }
    });

    handle.request_shutdown();
    let result = run.await;

    assert!(matches!(result, Ok(())), "{result:?}");
    assert!(!calls.load(Ordering::SeqCst));
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[test]
fn a_drop_panic_in_the_unused_run_keeps_the_preparation_error() {
    Probe::start("prepare-run-drop").finish(0);
}

#[test]
fn a_discarded_callback_releases_the_listener_in_its_panic_payload() {
    Probe::start("prepare-payload-rebind").finish(0);
}

#[tokio::test(start_paused = true)]
async fn a_discarded_callback_can_panic_again_while_dropping_the_payload() {
    let (send, mut dropped) = oneshot::channel();
    discard_callback(PanicOnDrop(Some(send))).await;
    dropped.try_recv().unwrap();
}

async fn discard_callback<T: Send + 'static>(payload: T) {
    use std::panic::panic_any;

    struct PanicWith<T: Send + 'static>(Option<T>);

    impl<T: Send + 'static> Drop for PanicWith<T> {
        fn drop(&mut self) {
            panic_any(self.0.take().unwrap());
        }
    }

    let app = App::new("shop");
    app.shutdown_handle().request_shutdown();
    let capture = PanicWith(Some(payload));
    app.run_prepared(
        |_| async { panic!("prepared after shutdown") },
        move |_, ()| {
            drop(capture);

            future::ready(Ok(()))
        },
    )
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_drop_panic_in_skipped_preparation_preserves_registration_errors() {
    let (send, mut dropped) = oneshot::channel();
    let capture = PanicOnDrop(Some(send));
    let result = App::new("shop")
        .config_section::<Shop>("app")
        .run_prepared(
            move |_| {
                drop(capture);
                future::ready(Ok(()))
            },
            |_, ()| async { panic!("ran before validation") },
        )
        .await;
    dropped.try_recv().unwrap();
    assert!(
        matches!(
            result,
            Err(RunError::Startup(StartupError::Registration(_)))
        ),
        "{result:?}"
    );
}

#[test]
fn a_drop_panic_during_preparation_cleanup_preserves_clock_errors() {
    Probe::start("prepare-discard-overflow").finish(0);
}

#[cfg(unix)]
#[test]
fn a_drop_panic_during_preparation_cleanup_still_flushes_stderr() {
    Probe::start_blocked("prepare-discard-flush").finish(0);
}

#[cfg(unix)]
#[test]
fn a_settings_drop_panic_preserves_preparation_failure_and_flushes_stderr() {
    Probe::start_blocked("prepare-settings-error").finish(0);
}

#[cfg(unix)]
#[test]
fn a_settings_drop_panic_preserves_failure_during_shutdown_and_flushes_stderr() {
    Probe::start_blocked("prepare-settings-stop").finish(0);
}

// Hands a bound socket to a callback that is discarded, and expects its address to be free.
pub async fn rebind_discarded_listener() {
    // Keep other tests from inheriting the socket while spawning probes.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    discard_callback(listener).await;
    TcpListener::bind(address).unwrap();
}

pub async fn discard_unused_run() {
    let (send, mut dropped) = oneshot::channel();
    let capture = PanicOnDrop(Some(send));
    let result = App::new("shop")
        .configure(|config| config.without_files().without_environment())
        .run_prepared(
            |_| async { Err::<(), TaskError>(io::Error::from(io::ErrorKind::AddrInUse).into()) },
            move |_, ()| {
                drop(capture);
                future::ready(Ok(()))
            },
        )
        .await;

    let Err(RunError::Task(error)) = result else {
        panic!("expected the preparation error: {result:?}");
    };
    assert_eq!(
        error.downcast::<io::Error>().unwrap().kind(),
        io::ErrorKind::AddrInUse
    );
    dropped.try_recv().unwrap();
}

pub async fn discard_preparation(case: &str) {
    let app = App::new("shop").config_section::<Shop>("shop");
    let overflow = case == "prepare-discard-overflow";
    let total = if overflow { Duration::MAX } else { LIMIT };
    let stop = app.shutdown_handle();
    let (send, mut dropped) = oneshot::channel();
    let capture = PanicOnDrop(Some(send));
    let (notify, observer) = oneshot::channel();
    let run = app.shutdown_budget(total).run_prepared(
        move |cx| async move {
            notify.send(cx.lifecycle().clone()).unwrap();
            stop.request_shutdown();
            if !overflow {
                cx.closed().await;
                tracing::info!("blocked output");
            }

            Ok(())
        },
        move |_, ()| {
            drop(capture);

            future::ready(Ok(()))
        },
    );

    let (result, ()) = tokio::join!(run, async {
        observer.await.unwrap().stopped().await;
        if !overflow {
            // The blocked stderr flush is the only remaining wait.
            time::advance(total).await;
        }
    });

    dropped.try_recv().unwrap();
    if overflow {
        assert!(matches!(result, Err(RunError::Clock(_))), "{result:?}");
    } else {
        assert!(
            matches!(result, Err(RunError::ShutdownDeadline)),
            "{result:?}"
        );
    }
}

#[cfg(unix)]
pub async fn discard_settings(interrupt: bool) {
    #[derive(Deserialize, Validate)]
    #[validate(crate = "kelson::config::validator")]
    struct Settings {}

    impl Drop for Settings {
        fn drop(&mut self) {
            fs::write("dropped", []).unwrap();
            panic!("discarded settings");
        }
    }

    let app = App::new("shop")
        .config_section::<Settings>("shop")
        .shutdown_budget(LIMIT);
    let stop = app.shutdown_handle();
    let (notify, observer) = oneshot::channel();
    let run = app.run_prepared(
        move |cx| async move {
            notify.send(cx.lifecycle().clone()).unwrap();
            if interrupt {
                stop.request_shutdown();
                cx.closed().await;
            }

            tracing::info!("blocked output");

            Err("preparation failed".into())
        },
        |_, ()| async { panic!("ran after failure") },
    );

    let (result, ()) = tokio::join!(run, async {
        observer.await.unwrap().stopped().await;
        time::advance(LIMIT).await;
    });

    assert!(Path::new("dropped").exists());
    let Err(RunError::Multiple(errors)) = result else {
        panic!("expected preparation and flush errors: {result:?}");
    };

    let [RunError::Task(error), RunError::ShutdownDeadline] = errors.as_slice() else {
        panic!("{errors:?}");
    };
    assert_eq!(error.to_string(), "preparation failed");
}
