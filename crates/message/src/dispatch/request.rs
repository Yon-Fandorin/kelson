//! Requests run on the caller's task and commit before returning the reply.

use std::{
    any::{Any, TypeId},
    panic::AssertUnwindSafe,
    sync::Arc,
    time::Duration,
};

use futures_util::{FutureExt, future::BoxFuture};
use tokio::sync::Semaphore;

use super::{
    scope::{Output, Scope},
    stream::Stream,
};
use crate::{Error, Handler, Kind, Message, Request, Result, discard::discard, store::Entry};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

type Reply = Box<dyn Any + Send>;
type Invoke = dyn Fn(Scope, Entry) -> BoxFuture<'static, Result<(Reply, Output)>> + Send + Sync;

pub struct Call {
    message_type: TypeId,
    slots: Semaphore,
    invoke: Box<Invoke>,
}

impl Call {
    pub fn new<M: Message>(handler: impl Handler<M>) -> Result<Self> {
        if M::TOPIC.trim().is_empty()
            || M::VERSION == 0
            || !(1..=Semaphore::MAX_PERMITS).contains(&M::CONCURRENCY)
        {
            return Err(Error::from_kind(Kind::InvalidArgument).context("invalid request metadata"));
        }

        let handler = Arc::new(handler);

        Ok(Self {
            message_type: TypeId::of::<M>(),
            slots: Semaphore::new(M::CONCURRENCY),
            invoke: Box::new(move |scope, message| {
                let handler = handler.clone();

                Box::pin(async move {
                    let input = message.decode::<M>()?;
                    scope.check_start()?;

                    let mut cx = scope.into_cx();
                    let reply = handler.handle(&mut cx, input).await;
                    let scope = Scope::from(cx);
                    scope.check_start()?;

                    Ok((Box::new(reply?) as Reply, scope.output))
                })
            }),
        })
    }
}

impl Scope {
    pub async fn request<R: Request>(&self, request: R, stream: Stream) -> Result<R::Reply> {
        let app = &self.app;
        let permit = if self.meta.id.is_nil() {
            app.admit()?
        } else {
            self.permit.clone()
        };

        let timeout = app.clock.now().checked_add(REQUEST_TIMEOUT);
        let deadline = timeout
            .into_iter()
            .chain(self.deadline)
            .min()
            .ok_or_else(|| Error::msg("request deadline overflow"))?;

        let execute = async {
            app.start().await?;
            let route = app
                .requests
                .get(&(R::TOPIC, R::VERSION))
                .ok_or_else(|| Error::from_kind(Kind::NotFound).context("no request handler"))?;
            if route.message_type != TypeId::of::<R>() {
                return Err(
                    Error::from_kind(Kind::InvalidArgument).context("request type mismatch")
                );
            }

            let message = app.encode(request, Some(&self.meta), Default::default())?;
            let scope = Scope {
                app: app.clone(),
                stream,
                permit: permit.clone(),
                meta: message.meta.clone(),
                journal: self.journal,
                cancel: self.cancel.clone(),
                deadline: Some(deadline),
                expires_at: None,
                output: Output::default(),
            };

            let _slot = route.slots.acquire().await?;
            scope.check_start()?;

            (route.invoke)(scope, message).await
        };

        let (reply, output) = tokio::select! {
            biased;
            () = self.cancelled() => return Err(Error::from_kind(Kind::Cancelled)),
            () = app.clock.sleep_until(deadline) => return Err(Error::from_kind(Kind::DeadlineExceeded)),
            result = AssertUnwindSafe(execute).catch_unwind() => result.map_err(|payload| {
                discard(payload);

                Error::msg("request handler panicked")
            })??,
        };

        let reply = reply
            .downcast::<R::Reply>()
            .map_err(|_| Error::msg("request reply type mismatch"))?;

        app.commit(
            output,
            None,
            None,
            permit,
            Some((deadline, self.cancel.clone())),
        )
        .await?;

        Ok(*reply)
    }
}
