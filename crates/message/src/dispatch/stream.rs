//! Collects stream items locally or sends them to the caller's receiver.

use std::any::Any;

use crate::{Error, Kind, Result};

type Item = Box<dyn Any + Send + Sync>;

pub enum Stream {
    Local(Vec<Item>),
    Receiver(Box<dyn Fn(Item) -> Result<()> + Send + Sync>),
    Handler,
}

impl Stream {
    pub fn receiver<T: 'static>(receive: impl Fn(T) + Send + Sync + 'static) -> Self {
        Stream::Receiver(Box::new(move |item| {
            let value = item.downcast::<T>().map_err(|_| {
                Error::from_kind(Kind::InvalidArgument).context("wrong stream item type")
            })?;

            receive(*value);

            Ok(())
        }))
    }

    pub fn emit<T: Send + Sync + 'static>(&mut self, item: T) -> Result<()> {
        match self {
            Stream::Local(items) => {
                items.push(Box::new(item));

                Ok(())
            },
            Stream::Handler => {
                Err(Error::from_kind(Kind::FailedPrecondition).context("no stream receiver"))
            },
            Stream::Receiver(send) => send(Box::new(item)),
        }
    }

    pub fn emitted<T: 'static>(&self) -> impl Iterator<Item = &T> {
        let items = match self {
            Stream::Local(items) => items.as_slice(),
            _ => &[],
        };

        items.iter().filter_map(|item| item.downcast_ref())
    }
}
