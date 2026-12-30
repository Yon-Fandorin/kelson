use std::{
    mem,
    panic::{self, AssertUnwindSafe},
    pin::Pin,
    task::{Context, Poll},
};

// Drops a future through `dispose`, also when the caller drops it early.
pub struct Isolated<F: ?Sized>(Option<Pin<Box<F>>>);

impl<F: ?Sized> Isolated<F> {
    pub fn new(future: Pin<Box<F>>) -> Self {
        Self(Some(future))
    }
}

impl<F: Future + ?Sized> Future for Isolated<F> {
    type Output = F::Output;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match self.get_mut().0.as_mut() {
            Some(future) => future.as_mut().poll(cx),
            None => Poll::Pending,
        }
    }
}

impl<F: ?Sized> Drop for Isolated<F> {
    fn drop(&mut self) {
        dispose(self.0.take());
    }
}

// Drops a value whose destructor can run application code. A panic payload
// can hold resources, so drop it too. If that drop also panics, leak only
// the second payload.
fn dispose<T>(value: T) {
    if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(move || drop(value)))
        && let Err(second) = panic::catch_unwind(AssertUnwindSafe(move || drop(payload)))
    {
        mem::forget(second);
    }
}
