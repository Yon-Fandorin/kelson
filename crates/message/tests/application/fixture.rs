use std::{
    future::pending,
    time::{Duration, Instant},
};

use kelson_message::{Command, Cx, Error, Event, Handler, Kind, Request, Result};
use serde::{Deserialize, Serialize};

pub const SECOND: Duration = Duration::from_secs(1);

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.build", key = month)]
pub struct Build {
    pub month: u32,
    pub note: String,
}

pub fn build(month: u32) -> Build {
    Build {
        month,
        note: String::new(),
    }
}

#[derive(Event, Serialize, Deserialize)]
#[event(topic = "report.done")]
pub struct Done(pub u32);

#[derive(Event, Serialize, Deserialize)]
#[event(topic = "report.started", durable = false)]
pub struct Started;

#[derive(Request, Serialize, Deserialize)]
#[request(method = "report.read", response = u32, stream = u32, concurrency = 1)]
pub struct Read(pub u32);

#[derive(Request, Serialize, Deserialize)]
#[request(method = "report.remaining", response = Option<Instant>)]
pub struct Remaining;

pub struct Reports;

impl Handler<Build> for Reports {
    async fn handle(&self, cx: &mut Cx, job: Build) -> Result<()> {
        cx.publish(Done(job.month))?;
        match job.month {
            1 if cx.meta().attempt == 1 => {
                cx.publish(Started)?;

                Err(Error::from_kind(Kind::Unavailable))
            },
            2 => Err(Error::from_kind(Kind::InvalidArgument)),
            3 => cx.snooze(SECOND),
            7 => {
                cx.send(build(6))?;
                cx.dispatcher().send(build(4)).await?;

                Err(Error::from_kind(Kind::InvalidArgument))
            },
            8 => {
                assert!(cx.expires_at().is_some());
                assert_eq!(cx.call(Remaining).await?, cx.deadline());
                cx.call(Read(9)).await?;

                Ok(())
            },
            _ => Ok(()),
        }
    }
}

impl Handler<Done> for Reports {
    async fn handle(&self, _: &mut Cx, _: Done) -> Result<()> {
        Ok(())
    }
}

impl Handler<Remaining> for Reports {
    async fn handle(&self, cx: &mut Cx, _: Remaining) -> Result<Option<Instant>> {
        Ok(cx.deadline())
    }
}

impl Handler<Read> for Reports {
    async fn handle(&self, cx: &mut Cx, Read(month): Read) -> Result<u32> {
        assert!(cx.deadline().is_some());
        assert!(cx.expires_at().is_none());
        cx.send(build(month))?;
        if month == 0 {
            return pending().await;
        }

        if month == 5 {
            assert!(matches!(cx.emit("wrong"),Err(e) if e.kind()==Kind::InvalidArgument));
            cx.emit(month)?;

            return Err(Error::from_kind(Kind::InvalidArgument));
        }

        Ok(month)
    }
}
