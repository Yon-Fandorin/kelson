//! Limits the number of waiting messages and their total text size.

use std::collections::VecDeque;

use crate::WebSocketError;

const CAPACITY: usize = 1024;
const TEXT_BYTES: usize = 64 * 1024 * 1024;

// A binary message occupies a slot but keeps none of its payload.
pub enum Message {
    Text(String),
    Binary,
}

impl Message {
    fn text_bytes(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Binary => 0,
        }
    }
}

#[derive(Default)]
pub struct Queue {
    messages: VecDeque<Message>,
    bytes: usize,
}

impl Queue {
    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn push(&mut self, message: Message, limit: usize) -> Result<(), WebSocketError> {
        let bytes = message.text_bytes();
        if self.messages.len() == CAPACITY || bytes > TEXT_BYTES.max(limit) - self.bytes {
            return Err(WebSocketError::Overflow);
        }

        self.bytes += bytes;
        self.messages.push_back(message);

        Ok(())
    }

    pub fn pop(&mut self) -> Option<Message> {
        let message = self.messages.pop_front()?;
        self.bytes -= message.text_bytes();

        Some(message)
    }

    pub fn clear(&mut self) {
        self.messages.clear();
        self.bytes = 0;
    }
}
