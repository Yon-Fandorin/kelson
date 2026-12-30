//! Shutdown requests through the handle: before a run, before its first poll, and from unusual
//! contexts.

use std::{
    fmt, future, thread,
    time::{Duration, Instant},
};

#[cfg(feature = "http")]
use kelson::http::axum::Router;
use kelson::{
    App, RunError, ShutdownHandle, StartupError,
    lifecycle::{Clock, SystemClock},
};
use tokio::{runtime::Handle, time};

use crate::{
    fixtures::Shop,
    probe::{LIMIT, Probe},
};

#[test]
fn a_debug_writer_can_request_shutdown_while_formatting_the_handle() {
    Probe::start("debug-request").finish(0);
}

#[test]
fn a_thread_local_destructor_can_request_shutdown_after_tokio_teardown() {
    Probe::start("thread-exit").finish(0);
}

#[test]
fn discarding_an_idle_app_or_unpolled_run_closes_the_request_handle() {
    let app = App::new("idle");
    let stop = app.shutdown_handle();
    drop(app);
    stop.request_shutdown();
    assert_eq!(stop.requested_at(), None);

    let app = App::new("unused");
    let stop = app.shutdown_handle();
    drop(app.run());
    stop.request_shutdown();
    assert_eq!(stop.requested_at(), None);
}

#[tokio::test(start_paused = true)]
async fn a_request_before_the_first_poll_skips_startup_and_survives_completion() {
    fn check_handle<T: Clone + fmt::Debug + Send + Sync>() {}
    check_handle::<ShutdownHandle>();

    let app = App::new("shop").config_section::<Shop>("app");
    let first = app.shutdown_handle();
    let second = app.shutdown_handle();
    drop(first.clone());
    assert_eq!(second.requested_at(), None);

    let run = app.shutdown_budget(Duration::ZERO).run_with(|_| async {
        panic!("service started after shutdown");
    });
    let start = SystemClock.now();
    let runtime = Handle::current();
    thread::scope(|scope| {
        scope.spawn(|| {
            let _entered = runtime.enter();
            first.request_shutdown();
        });
    });

    time::advance(LIMIT).await;
    second.request_shutdown();
    run.await.unwrap();
    assert_eq!(second.requested_at(), Some(start));
    assert_eq!(first.requested_at(), Some(start));
}

#[tokio::test]
async fn deadline_overflow_requires_a_request_during_the_run() {
    let app = App::new("shop").shutdown_budget(Duration::MAX);
    app.shutdown_handle().request_shutdown();
    app.run().await.unwrap();

    let app = App::new("")
        .shutdown_budget(Duration::MAX)
        .configure(|config| config.without_files().without_environment());
    let result = app.run().await;
    let Err(RunError::Startup(StartupError::Config(error))) = result else {
        panic!("expected a configuration error: {result:?}");
    };
    assert_eq!(error.key, "app.name");
    assert_eq!(error.reason, "blank service name");
}

#[tokio::test(start_paused = true)]
async fn a_supervisor_subscribing_after_a_request_skips_validation() {
    let app = App::new("shop").config_section::<Shop>("app");
    let stop = app.shutdown_handle();
    let run = app.run();
    tokio::pin!(run);
    tokio::select! {
        biased;
        result = &mut run => panic!("unexpected return: {result:?}"),
        () = future::ready(()) => stop.request_shutdown(),
    }

    run.await.unwrap();
}

#[cfg(feature = "http")]
#[tokio::test]
async fn a_request_before_http_run_skips_listener_setup() {
    let app = App::new("shop").config_section::<Shop>("listen");
    let stop = app.shutdown_handle();
    let http = app.http(Router::new());
    stop.request_shutdown();
    http.run().await.unwrap();
}

pub fn debug_request() {
    struct Writer(ShutdownHandle);

    impl fmt::Write for Writer {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            if text.contains("requested_at") {
                self.0.request_shutdown();
            }

            Ok(())
        }
    }

    let app = App::new("shop");
    let handle = app.shutdown_handle();
    fmt::write(&mut Writer(handle.clone()), format_args!("{handle:?}")).unwrap();
    assert!(handle.requested_at().is_some());
}

pub fn request_on_thread_exit() {
    use std::{
        cell::Cell,
        sync::atomic::{AtomicBool, Ordering},
    };

    static AFTER_TEARDOWN: AtomicBool = AtomicBool::new(false);

    struct StopOnExit(ShutdownHandle);

    impl Drop for StopOnExit {
        fn drop(&mut self) {
            if Handle::try_current().is_err_and(|error| error.is_thread_local_destroyed()) {
                AFTER_TEARDOWN.store(true, Ordering::SeqCst);
            }

            self.0.request_shutdown();
        }
    }

    thread_local! {
        static STOP: Cell<Option<StopOnExit>> = const { Cell::new(None) };
    }

    // Once paused, Tokio checks its thread-local clock even after time resumes.
    time::pause();
    time::resume();
    let app = App::new("shop");
    let stop = app.shutdown_handle();
    let request = stop.clone();
    let before = Instant::now();
    thread::spawn(move || {
        // Register Tokio last so its destructor runs first on Linux.
        STOP.set(Some(StopOnExit(request)));
        assert!(Handle::try_current().unwrap_err().is_missing_context());
    })
    .join()
    .unwrap();

    // Other targets can run this destructor before Tokio's.
    #[cfg(target_os = "linux")]
    assert!(AFTER_TEARDOWN.load(Ordering::SeqCst));
    let first = stop.requested_at().unwrap();
    assert!((before..=Instant::now()).contains(&first));
    assert_eq!(app.shutdown_handle().requested_at(), Some(first));
}
