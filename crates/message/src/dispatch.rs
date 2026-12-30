//! Routes own typed handlers. Each invocation stages commands and durable events until commit.
//! It queues non-durable events and sends stream items immediately.

mod commit;
mod context;
mod control;
mod dispatcher;
mod encode;
mod options;
mod registration;
mod request;
mod route;
mod scope;
mod send;
mod state;
mod stream;
mod submission;
#[cfg(feature = "postgres")]
mod transaction;
#[cfg(feature = "postgres")]
mod write_in;

#[cfg(test)]
pub use self::route::Routes;
pub use self::{
    context::Cx,
    dispatcher::Dispatcher,
    options::SendOptions,
    route::Route,
    scope::Output,
    state::{DEFAULT_APPLICATION_GROUP, Dispatch},
    submission::Submission,
};

#[cfg(test)]
mod tests;
