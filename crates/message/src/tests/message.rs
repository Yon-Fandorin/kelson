//! Messages and a handler shared by unit tests.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{Command, Cx, Event, Handler, Message, Result};

pub const APP: &str = "application";
pub const SECOND: Duration = Duration::from_secs(1);

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.build", key = id)]
pub struct Build {
    pub id: u32,
}

#[derive(Event, Serialize, Deserialize)]
#[event(topic = "report.ready")]
pub struct Ready;

pub struct Ignore;

impl<M: Message<Reply = ()>> Handler<M> for Ignore {
    async fn handle(&self, _: &mut Cx, _: M) -> Result<()> {
        Ok(())
    }
}
