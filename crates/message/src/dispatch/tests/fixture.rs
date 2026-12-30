use serde::{Deserialize, Serialize};

use crate::{
    Command, Cx, DeliveryPolicy, Handler, Result,
    dispatch::Routes,
    tests::{APP, Build, Ignore, Ready},
};

#[derive(Command, Deserialize, Serialize)]
#[command(topic = "report.cache", durable = false)]
pub struct Cache;

pub struct Stage;

impl Handler<Build> for Stage {
    async fn handle(&self, cx: &mut Cx, _: Build) -> Result<()> {
        cx.publish(Ready)?;
        cx.send(Cache)?;

        Ok(())
    }
}

pub fn routes(handler: impl Handler<Build>, policy: DeliveryPolicy) -> Result<Routes> {
    let mut routes = Routes::default();
    routes.register::<Build>(APP, handler, policy)?;
    routes.register::<Ready>("one", Ignore, DeliveryPolicy::default())?;
    routes.register::<Ready>("two", Ignore, DeliveryPolicy::default())?;
    routes.register::<Cache>(APP, Ignore, DeliveryPolicy::default())?;

    Ok(routes)
}
