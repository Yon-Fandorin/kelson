//! Checks when spawned tasks release their permits and concurrency slots.

use std::{future::ready, num::NonZeroUsize, sync::mpsc};

use kelson_lifecycle::{AdmitError, ConcurrencyLimit, Handle, Lifecycle};
use tokio::sync::oneshot;

use crate::support::poll_once;

#[tokio::test]
async fn a_spawned_task_holds_its_permit_across_awaits_and_returns_its_result() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let handle = service.handle();
    let (started, running) = oneshot::channel();
    let task = handle.try_admit().unwrap().spawn(async move {
        started.send(()).unwrap();
        handle.closed().await;

        42
    });

    running.await.unwrap();
    let drain = service.quiesce();
    assert!(poll_once(drain.wait()).is_pending());
    assert_eq!(task.await.unwrap(), 42);
    assert!(poll_once(drain.wait()).is_ready());
}

#[tokio::test]
async fn a_panicking_task_releases_the_slot_and_permit() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let limit = service.handle().limited(NonZeroUsize::MIN);

    let task = limit
        .try_admit()
        .unwrap()
        .spawn(async { panic!("export failed") });
    assert!(task.await.unwrap_err().is_panic());
    assert!(limit.try_admit().is_ok());
    assert!(poll_once(service.quiesce().wait()).is_ready());
}

#[tokio::test]
async fn abort_before_the_first_poll_drops_work_before_its_permit() {
    #[derive(Debug)]
    struct ObserveOnDrop {
        handle: Handle,
        limit: ConcurrencyLimit,
        observations: mpsc::Sender<(usize, Option<AdmitError>)>,
    }

    impl Drop for ObserveOnDrop {
        fn drop(&mut self) {
            let in_flight = self.handle.in_flight();
            let error = self.limit.try_admit().err();
            let _ = self.observations.send((in_flight, error));
        }
    }

    let mut service = Lifecycle::new();
    service.mark_ready();
    let handle = service.handle();
    let limit = handle.limited(NonZeroUsize::MIN);
    let (observations, drops) = mpsc::channel();
    let work = || {
        ready(ObserveOnDrop {
            handle: handle.clone(),
            limit: limit.clone(),
            observations: observations.clone(),
        })
    };

    let ordinary = handle.try_admit().unwrap().spawn(work());
    ordinary.abort();
    assert!(ordinary.await.unwrap_err().is_cancelled());

    let limited = limit.try_admit().unwrap().spawn(work());
    limited.abort();
    assert!(limited.await.unwrap_err().is_cancelled());

    assert_eq!(
        drops.try_iter().collect::<Vec<_>>(),
        [(1, None), (1, Some(AdmitError::AtCapacity))]
    );
    assert_eq!(handle.in_flight(), 0);
    assert!(limit.try_admit().is_ok());
}
