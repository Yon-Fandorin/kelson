use kelson_message::{
    Command, Cx, DeliveryPolicy, Dispatcher, Error, Event, Handler, Journal, Kind, OnExhausted,
    Result,
};
use serde::{Deserialize, Serialize};

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report.build", key = month, retry(max = 0))]
pub struct Build {
    pub month: u32,
}

#[derive(Event, Serialize, Deserialize)]
#[event(topic = "report.built")]
pub struct Built(pub u32);

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "cache.warm", durable = false)]
pub struct Warm;

pub struct Reports;

impl Handler<Build> for Reports {
    async fn handle(&self, cx: &mut Cx, job: Build) -> Result<()> {
        cx.publish(Built(job.month))?;
        cx.send(Warm)?;
        if job.month == 0 && cx.meta().attempt == 1 {
            return Err(Error::from_kind(Kind::InvalidArgument)
                .context("missing month")
                .arg("year", 2026)
                .arg("details", [1, 2]));
        }

        Ok(())
    }
}

impl Handler<Warm> for Reports {
    async fn handle(&self, _: &mut Cx, _: Warm) -> Result<()> {
        Ok(())
    }
}

impl Handler<Built> for Reports {
    async fn handle(&self, _: &mut Cx, _: Built) -> Result<()> {
        Ok(())
    }
}

pub fn reports(store: impl Into<Journal>) -> Result<Dispatcher> {
    let mut app = Dispatcher::new("jobs");
    app.journal(store)?;
    app.set_policy::<Build>(
        DeliveryPolicy::for_message::<Build>().on_exhausted(OnExhausted::Block),
    )?;
    app.handle::<Build>(Reports)?;
    app.handle::<Warm>(Reports)?;
    app.subscribe::<Built>("mail", Reports)?;

    Ok(app)
}
