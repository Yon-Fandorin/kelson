use tokio::sync::oneshot;

use crate::{Id, connection::routes::Shared};

pub struct Outbound {
    message: String,
    plain_stream: Option<Id>,
    flushed: Option<oneshot::Sender<()>>,
}

impl Outbound {
    pub fn new(message: String, flushed: Option<oneshot::Sender<()>>) -> Self {
        Self {
            message,
            plain_stream: None,
            flushed,
        }
    }

    pub fn request(message: String, plain_stream: Option<Id>) -> Self {
        Self {
            message,
            plain_stream,
            flushed: None,
        }
    }

    // The write starts, so a stream that this request opened takes what the peer sends from now on.
    // `queued` messages were taken from the transport before, and still wait for the driver.
    pub fn start(self, shared: &Shared, queued: usize) -> (String, Completion) {
        if let Some(id) = self.plain_stream {
            shared.start_plain_stream(&id, queued);
        }

        (self.message, Completion(self.flushed))
    }
}

#[derive(Default)]
pub struct Completion(Option<oneshot::Sender<()>>);

impl Completion {
    pub fn complete(&mut self) {
        if let Some(done) = self.0.take() {
            let _ = done.send(());
        }
    }
}
