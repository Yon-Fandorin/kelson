//! Hand polling of futures with a no-op or a test-specific waker.

use std::{
    pin::{Pin, pin},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};

pub fn poll_once<F: Future>(future: F) -> Poll<F::Output> {
    pin!(future).poll(&mut Context::from_waker(Waker::noop()))
}

pub fn register(wait: Pin<&mut impl Future>) -> Arc<Signal> {
    let signal = Arc::new(Signal::default());
    register_waker(wait, signal.clone());

    signal
}

pub fn register_waker(wait: Pin<&mut impl Future>, waker: impl Into<Waker>) {
    let waker = waker.into();
    assert!(wait.poll(&mut Context::from_waker(&waker)).is_pending());
}

#[derive(Default)]
pub struct Signal {
    pub woken: AtomicBool,
}

impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        self.woken.store(true, Ordering::Relaxed);
    }
}
