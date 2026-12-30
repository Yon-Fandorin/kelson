//! A queued operation keeps its input until the writer commits it or its caller withdraws it.

use std::{
    borrow::Borrow,
    sync::{Arc, mpsc::Sender},
};

use tokio::sync::oneshot;

use super::{error::storage_failure, gate::Gate, journal::Journal};
use crate::{Error, Result};

pub enum Policy {
    New(Arc<Gate>),
    Started,
    Wait,
    Prune,
    Reclaim,
}

impl Policy {
    pub fn isolated(&self) -> bool {
        matches!(self, Self::Prune | Self::Reclaim)
    }
}

pub struct Request {
    pub bytes: usize,
    pub policy: Policy,
    pub job: Box<dyn Job>,
}

impl Request {
    pub fn send<A: ?Sized + 'static, O: Send + 'static, T: Send + 'static>(
        tx: Sender<Request>,
        input: impl Borrow<A> + Send + 'static,
        operation: fn(&Journal, &A) -> Result<O>,
        bytes: usize,
        policy: Policy,
        wrap: impl FnOnce(&A, O) -> T + Send + 'static,
    ) -> oneshot::Receiver<Result<T>> {
        let (send, receive) = oneshot::channel();
        let job = Operation {
            input,
            operation,
            result: None,
            reply: move |input: &A, result: Result<O>| {
                let _ = send.send(result.map(|value| wrap(input, value)));
            },
        };

        let _ = tx.send(Request {
            bytes,
            policy,
            job: Box::new(job),
        });

        receive
    }
}

// A request keeps its input for replay. The one-shot reply is consumed only after COMMIT.
pub trait Job: Send {
    fn apply(&mut self, journal: &Journal) -> Result<()>;
    fn respond(self: Box<Self>, error: Option<Error>);
}

struct Operation<I, A: ?Sized, O, F> {
    input: I,
    operation: fn(&Journal, &A) -> Result<O>,
    result: Option<Result<O>>,
    reply: F,
}

impl<I: Borrow<A> + Send, A: ?Sized, O: Send, F: FnOnce(&A, Result<O>) + Send> Job
    for Operation<I, A, O, F>
{
    fn apply(&mut self, journal: &Journal) -> Result<()> {
        let db = &journal.db;
        db.execute_batch("SAVEPOINT request")?;
        let result = (self.operation)(journal, self.input.borrow());
        if let Err(error) = &result {
            if db.is_autocommit() || storage_failure(error) {
                return result.map(drop);
            }

            db.execute_batch("ROLLBACK TO request")?;
        }

        db.execute_batch("RELEASE request")?;
        self.result = Some(result);

        Ok(())
    }

    fn respond(self: Box<Self>, error: Option<Error>) {
        if let Some(result) = error.map(Err).or(self.result) {
            (self.reply)(self.input.borrow(), result);
        }
    }
}
