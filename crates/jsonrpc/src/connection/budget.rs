//! Reserves memory for queued items and wakes senders when space becomes available.

use std::sync::Arc;

use tokio::sync::{
    Notify, Semaphore,
    mpsc::{self, error::TrySendError},
};

use crate::Incoming;

// Memory, in estimated bytes, that the items waiting in a set of queues may take together.
pub struct Budget(Arc<Memory>);

struct Memory {
    bytes: Semaphore,
    room: Option<Notify>,
}

impl Budget {
    pub fn new(bytes: usize, wait: bool) -> Self {
        Self(Arc::new(Memory {
            bytes: Semaphore::new(bytes.min(Semaphore::MAX_PERMITS)),
            room: wait.then(Notify::new),
        }))
    }

    // Never hold a channel slot across the wait, since dropping a stream drains its reservations.
    pub async fn send<T>(
        &self,
        queue: &mpsc::Sender<Queued<T>>,
        mut item: T,
        bytes: usize,
    ) -> Result<(), TrySendError<T>> {
        loop {
            match (self.try_send(queue, item, bytes), &self.0.room) {
                (Err(TrySendError::Full(held)), Some(room)) => {
                    item = held;
                    tokio::select! {
                        () = room.notified() => {},
                        () = queue.closed() => return Err(TrySendError::Closed(item)),
                    }
                },
                (result, _) => return result,
            }
        }
    }

    // Queues `item` if the queue has a free slot and `bytes` fit the budget. An empty queue takes
    // one item whatever its size, so that an item over the budget still arrives.
    //
    // Only one task at a time may send into a queue, or a slot that another one has reserved would
    // look like a queued item.
    pub fn try_send<T>(
        &self,
        queue: &mpsc::Sender<Queued<T>>,
        item: T,
        bytes: usize,
    ) -> Result<(), TrySendError<T>> {
        let slot = match queue.try_reserve() {
            Ok(slot) => slot,
            Err(TrySendError::Full(())) => return Err(TrySendError::Full(item)),
            Err(TrySendError::Closed(())) => return Err(TrySendError::Closed(item)),
        };

        let share = u32::try_from(bytes)
            .ok()
            .and_then(|bytes| self.0.bytes.try_acquire_many(bytes).ok());
        // The slot reserved above is the only one that is not free in an empty queue.
        let empty = queue.capacity() + 1 == queue.max_capacity();
        let bytes = match share {
            Some(permit) => {
                permit.forget();

                bytes
            },
            None if empty => 0,
            None => return Err(TrySendError::Full(item)),
        };

        slot.send(Queued {
            item,
            _share: Share {
                memory: self.0.clone(),
                bytes,
            },
        });

        Ok(())
    }
}

// Item in a queue. It keeps its share of the `Budget` until it is taken out or dropped.
pub struct Queued<T> {
    item: T,
    _share: Share,
}

impl<T> Queued<T> {
    pub fn into_item(self) -> T {
        self.item
    }
}

impl Queued<Incoming> {
    pub fn is_request(&self) -> bool {
        matches!(self.item, Incoming::Request { .. })
    }
}

// Keep the release and the wake in the same two words as an owned semaphore permit.
struct Share {
    memory: Arc<Memory>,
    bytes: usize,
}

impl Drop for Share {
    fn drop(&mut self) {
        if self.bytes != 0 {
            self.memory.bytes.add_permits(self.bytes);
        }

        // Even an oversized item that held no bytes can leave its queue empty.
        if let Some(room) = &self.memory.room {
            // If the sole reader has just failed to send and has yet to start waiting,
            // `notify_one` saves a permit for it. `notify_waiters` would lose the wakeup.
            room.notify_one();
        }
    }
}
