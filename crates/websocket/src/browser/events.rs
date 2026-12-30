//! Orders browser events and wakes the tasks that wait for them.

use std::{
    cell::RefCell,
    io, mem,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use super::queue::{Message, Queue};
use crate::WebSocketError;

#[derive(Default)]
pub struct Events {
    pub open: bool,
    queue: Queue,
    local_close: bool,
    // A clean peer close delivers one EOF. Keep the terminal state after delivery.
    end: Option<Result<(), WebSocketError>>,
    pub peer_close_code: Option<u16>,
    reader: Option<Waker>,
    writer: Option<Waker>,
}

impl Events {
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    pub fn ended(&self) -> bool {
        self.local_close || self.end.is_some()
    }

    pub fn push(&mut self, message: Result<Message, WebSocketError>, limit: usize) {
        if self.ended() {
            return;
        }

        if let Err(error) = message.and_then(|message| self.queue.push(message, limit)) {
            self.finish(error);
        }
    }

    pub fn finish(&mut self, error: WebSocketError) {
        self.end.get_or_insert(Err(error));
    }

    pub fn close(&mut self, clean: bool, code: u16) {
        if self.end.is_some() {
            return;
        }

        if !self.local_close && !matches!(code, 1005 | 1006) {
            self.peer_close_code = Some(code);
        }

        let aborted = || Arc::new(io::Error::from(io::ErrorKind::ConnectionAborted));
        self.end = Some(if !self.open {
            Err(WebSocketError::Connect(aborted()))
        } else if clean {
            Ok(())
        } else {
            Err(WebSocketError::Io(aborted()))
        });
    }

    pub fn start_close(&mut self) {
        self.local_close = true;
        self.queue.clear();
    }

    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    pub fn drop_receiver(&mut self) {
        self.reader = None;
        self.queue.clear();
    }

    pub fn poll_open(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), WebSocketError>> {
        if self.open {
            return Poll::Ready(Ok(()));
        }

        self.poll_end(cx)
    }

    pub fn poll_end(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), WebSocketError>> {
        if let Some(result) = &self.end {
            return Poll::Ready(result.clone());
        }

        self.writer = Some(cx.waker().clone());
        Poll::Pending
    }

    pub fn poll_message(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Result<Option<String>, WebSocketError>> {
        if self.local_close {
            return Poll::Ready(Err(WebSocketError::Closed));
        }

        if let Some(message) = self.queue.pop() {
            return Poll::Ready(match message {
                Message::Text(text) => Ok(Some(text)),
                Message::Binary => Err(WebSocketError::Binary),
            });
        }

        if let Some(result) = &mut self.end {
            return Poll::Ready(mem::replace(result, Err(WebSocketError::Closed)).map(|()| None));
        }

        self.reader = Some(cx.waker().clone());
        Poll::Pending
    }
}

// Waking either half can immediately poll the socket again.
pub fn update(events: &RefCell<Events>, change: impl FnOnce(&mut Events)) {
    let (reader, writer) = {
        let mut events = events.borrow_mut();
        let opening = !events.open;
        change(&mut events);
        let writer = if events.ended() || opening && events.open {
            events.writer.take()
        } else {
            None
        };

        (events.reader.take(), writer)
    };

    if let Some(waker) = reader {
        waker.wake();
    }
    if let Some(waker) = writer {
        waker.wake();
    }
}

#[cfg(test)]
mod tests;
