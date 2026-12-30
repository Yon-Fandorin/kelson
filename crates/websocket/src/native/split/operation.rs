use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll},
};

use futures_util::task::{ArcWake, AtomicWaker, waker_ref};
use tokio::io::{AsyncRead, AsyncWrite};

use super::state::State;
use crate::{
    WebSocketError,
    native::{keep_alive::KeepAlive, stream::Socket},
};

pub struct Shared<S> {
    state: Mutex<State<S>>,
    waiters: Arc<Waiters>,
}

impl<S> Shared<S> {
    pub fn new(state: State<S>) -> Self {
        Self {
            state: Mutex::new(state),
            waiters: Arc::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<S>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Shared<S> {
    pub fn take_for_close(&self) -> Result<(Socket<S>, Option<KeepAlive>), WebSocketError> {
        let parts = self.lock().take()?;
        self.waiters.receive.wake();

        Ok(parts)
    }
}

// The socket and timer may remember only the last waker. Neither holds the connection alive.
#[derive(Default)]
struct Waiters {
    send: AtomicWaker,
    receive: AtomicWaker,
}

impl Waiters {
    fn for_direction(&self, direction: Direction) -> (&AtomicWaker, &AtomicWaker) {
        match direction {
            Direction::Send => (&self.send, &self.receive),
            Direction::Receive => (&self.receive, &self.send),
        }
    }
}

impl ArcWake for Waiters {
    fn wake_by_ref(waiters: &Arc<Self>) {
        waiters.send.wake();
        waiters.receive.wake();
    }
}

#[derive(Clone, Copy)]
pub enum Direction {
    Send,
    Receive,
}

// Owns the cancellation decision across polls, but holds the lock for only one poll.
pub struct Operation<'a, S: AsyncRead + AsyncWrite + Unpin> {
    shared: &'a Shared<S>,
    direction: Direction,
    done: bool,
}

impl<'a, S: AsyncRead + AsyncWrite + Unpin> Operation<'a, S> {
    pub fn new(shared: &'a Shared<S>, direction: Direction) -> Self {
        Self {
            shared,
            direction,
            done: false,
        }
    }

    pub fn poll<T>(
        &mut self,
        cx: &mut Context<'_>,
        poll: impl FnOnce(&mut State<S>, &mut Context<'_>) -> Poll<Result<T, WebSocketError>>,
    ) -> Poll<Result<T, WebSocketError>> {
        let waiters = &self.shared.waiters;
        let (own, other) = waiters.for_direction(self.direction);
        own.register(cx.waker());

        let proxy = waker_ref(waiters);
        let mut state = self.shared.lock();
        let result = poll(&mut state, &mut Context::from_waker(&proxy));
        self.done = result.is_ready();
        let finished_send = match (&result, self.direction) {
            (Poll::Ready(sent), Direction::Send) => state.finish_send(sent.as_ref().err()),
            _ => false,
        };

        // Once a send finishes, the receiver must resume flushing replies and polling the timer.
        let notify = finished_send || state.is_closed();
        drop(state);

        if self.done {
            own.take();
        }

        if notify {
            other.wake();
        }

        result
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Drop for Operation<'_, S> {
    fn drop(&mut self) {
        if self.done {
            return;
        }

        let (own, other) = self.shared.waiters.for_direction(self.direction);
        own.take();

        let mut state = self.shared.lock();
        let ended = match self.direction {
            Direction::Send => state.cancel_send(),
            Direction::Receive => state.cancel_receive(),
        };

        drop(state);

        if ended {
            other.wake();
        }
    }
}
