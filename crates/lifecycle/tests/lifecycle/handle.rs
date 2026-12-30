//! Service phases and the lifetime of work admitted through a handle.

use std::{
    fmt,
    pin::pin,
    sync::{Arc, OnceLock, atomic::Ordering, mpsc},
    task::Wake,
    thread,
    time::Duration,
};

use kelson_lifecycle::{Handle, Lifecycle, Phase};

use crate::support::{poll_once, register, register_waker};

#[test]
fn started_waits_for_readiness_or_an_early_stop() {
    let mut service = Lifecycle::new();
    let handle = service.handle();
    let mut started = pin!(handle.started());
    let waiter = register(started.as_mut());
    service.mark_ready();
    assert!(waiter.woken.load(Ordering::Relaxed));
    assert!(poll_once(started).is_ready());
    assert!(poll_once(handle.started()).is_ready());

    let service = Lifecycle::new();
    let handle = service.handle();
    let mut started = pin!(handle.started());
    let waiter = register(started.as_mut());
    drop(service);
    assert!(waiter.woken.load(Ordering::Relaxed));
    assert!(poll_once(started).is_ready());
}

#[test]
fn losing_the_controller_closes_admission_before_it_wakes_waiters() {
    // Records the phase, and whether admission succeeds, at the moment it is woken.
    struct ObserveOnWake {
        handle: Handle,
        seen: OnceLock<(Phase, bool)>,
    }

    impl Wake for ObserveOnWake {
        fn wake(self: Arc<Self>) {
            let phase = self.handle.phase();
            let admitted = self.handle.try_admit().is_some();
            let _ = self.seen.set((phase, admitted));
        }
    }

    let mut service = Lifecycle::new();
    service.mark_ready();
    let handle = service.handle();
    let permit = handle.try_admit().unwrap();
    let mut closed = pin!(handle.closed());
    let mut cancelled = pin!(permit.cancelled());
    let listener = register(closed.as_mut());
    let worker = Arc::new(ObserveOnWake {
        handle: handle.clone(),
        seen: OnceLock::new(),
    });
    register_waker(cancelled.as_mut(), worker.clone());

    drop(service);
    assert!(listener.woken.load(Ordering::Relaxed));
    // A worker woken by cancellation must not be able to admit new work.
    assert_eq!(worker.seen.get(), Some(&(Phase::Stopped, false)));
    assert!(poll_once(closed).is_ready());
    assert!(poll_once(cancelled).is_ready());
}

#[test]
fn permit_debug_shows_cancellation_without_the_tracker_address() {
    let mut service = Lifecycle::new();
    service.mark_ready();
    let permit = service.handle().try_admit().unwrap();
    assert_eq!(format!("{permit:?}"), "Permit { cancelled: false, .. }");

    drop(service);
    assert_eq!(format!("{permit:?}"), "Permit { cancelled: true, .. }");
}

#[test]
fn a_debug_writer_can_drop_the_controller_while_formatting_the_handle() {
    struct StopOnReady(Option<Lifecycle>);

    impl fmt::Write for StopOnReady {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            if text.contains("Ready") {
                drop(self.0.take());
            }

            Ok(())
        }
    }

    let mut service = Lifecycle::new();
    service.mark_ready();
    let handle = service.handle();
    let permit = handle.try_admit().unwrap();
    let (done, finished) = mpsc::channel();
    let formatter = thread::spawn(move || {
        let mut writer = StopOnReady(Some(service));
        fmt::write(&mut writer, format_args!("{handle:?}")).unwrap();
        done.send(handle.phase()).unwrap();
    });

    let phase = finished.recv_timeout(Duration::from_secs(5)).unwrap();
    formatter.join().unwrap();
    assert_eq!(phase, Phase::Stopped);
    assert!(poll_once(permit.cancelled()).is_ready());
}
