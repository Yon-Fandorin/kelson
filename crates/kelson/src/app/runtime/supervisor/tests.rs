//! Tests shutdown during admission and the priority of reports sent to the caller.

use std::{
    future, panic,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use tokio::sync::oneshot;

use super::{
    super::fixture::{in_child_process, inputs},
    Service, prefer_report, start,
};
use crate::{RunError, shutdown::Control};

#[tokio::test(start_paused = true)]
async fn shutdown_at_open_flushes_output_before_dropping_the_unused_worker() {
    static FLUSHED: AtomicBool = AtomicBool::new(false);

    struct UnusedWorker;

    impl Drop for UnusedWorker {
        fn drop(&mut self) {
            panic::panic_any(FLUSHED.load(Ordering::SeqCst));
        }
    }

    if !in_child_process() {
        return;
    }

    let mut control = Control::new();
    control.request_on_open = true;
    control.after_flush = Some(|| FLUSHED.store(true, Ordering::SeqCst));
    let capture = UnusedWorker;
    let service = Service::run(move |_| async move {
        drop(capture);

        Ok(())
    });
    let result = start(control, inputs(), Some(service)).await;

    let Err(RunError::Join(error)) = result else {
        panic!("expected the unused worker to panic: {result:?}");
    };

    let payload = error.into_panic();
    assert_eq!(payload.downcast_ref::<bool>(), Some(&true));
}

#[tokio::test]
async fn shutdown_at_open_contains_drop_panics_of_the_prepared_value_and_the_unused_run() {
    static PREPARED: AtomicBool = AtomicBool::new(false);
    static RESOURCE_DROPS: AtomicUsize = AtomicUsize::new(0);
    static RUN_DROPS: AtomicUsize = AtomicUsize::new(0);
    static RAN: AtomicBool = AtomicBool::new(false);

    struct PanicOnDrop(&'static AtomicUsize);

    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
            panic!("unused value dropped");
        }
    }

    if !in_child_process() {
        return;
    }

    let mut control = Control::new();
    control.request_on_open = true;
    let resource = PanicOnDrop(&RESOURCE_DROPS);
    let capture = PanicOnDrop(&RUN_DROPS);
    let service = Service::prepare(
        move |_| async move {
            PREPARED.store(true, Ordering::SeqCst);

            Ok(resource)
        },
        move |_, _| {
            RAN.store(true, Ordering::SeqCst);
            drop(capture);

            future::ready(Ok(()))
        },
    );
    let result = start(control, inputs(), Some(service)).await;

    assert!(matches!(result, Ok(())), "{result:?}");
    assert!(PREPARED.load(Ordering::SeqCst));
    assert!(!RAN.load(Ordering::SeqCst));
    assert_eq!(RESOURCE_DROPS.load(Ordering::SeqCst), 1);
    assert_eq!(RUN_DROPS.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_startup_report_sent_during_the_join_takes_priority_over_success() {
    let (report, early) = oneshot::channel();
    let completion = async {
        report.send(Err(RunError::ShutdownDeadline)).unwrap();

        Ok(())
    };

    let result = prefer_report(early, completion).await;
    assert!(
        matches!(result, Err(RunError::ShutdownDeadline)),
        "{result:?}"
    );
}

#[tokio::test]
async fn forced_shutdown_takes_priority_over_a_concurrent_startup_report() {
    let (force, forced) = oneshot::channel();
    let startup = async {
        force.send(Err(RunError::Forced)).unwrap();

        Err(RunError::ShutdownDeadline)
    };

    let result = prefer_report(forced, startup).await;
    assert!(matches!(result, Err(RunError::Forced)), "{result:?}");
}
