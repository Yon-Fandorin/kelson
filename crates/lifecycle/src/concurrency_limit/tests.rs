use std::{
    pin::pin,
    sync::OnceLock,
    task::{Context, Wake, Waker},
};

use super::*;
use crate::Lifecycle;

#[test]
fn the_last_slot_is_free_when_the_drain_wakes() {
    struct ObserveSlot {
        slots: Arc<Semaphore>,
        free_at_wake: OnceLock<usize>,
    }

    impl Wake for ObserveSlot {
        fn wake(self: Arc<Self>) {
            let _ = self.free_at_wake.set(self.slots.available_permits());
        }
    }

    let mut service = Lifecycle::new();
    service.mark_ready();
    let limit = service.handle().limited(NonZeroUsize::MIN);
    let permit = limit.try_admit().unwrap();
    let drain = service.quiesce();

    let observer = Arc::new(ObserveSlot {
        slots: limit.slots.clone(),
        free_at_wake: OnceLock::new(),
    });
    let waker = Waker::from(observer.clone());
    let mut wait = pin!(drain.wait());
    assert!(
        wait.as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );

    drop(permit);
    assert_eq!(observer.free_at_wake.get(), Some(&1));
}
