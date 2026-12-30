use std::sync::Arc;

use tokio::sync::Notify;

use crate::{
    CommandId, Cx, DeliveryPolicy, Handler, Result,
    dispatch::{Dispatch, Routes},
    memory::Memory,
    tests::{APP, Build, Time},
    worker::Settings,
};

pub fn app(handler: impl Handler<Build>, policy: DeliveryPolicy) -> Arc<Dispatch> {
    let mut routes = Routes::default();
    routes.register::<Build>(APP, handler, policy).unwrap();

    Dispatch::new("test", Arc::new(Time::default()), routes)
}

pub fn enqueue(app: &Dispatch, memory: &Memory, count: u32) -> Vec<CommandId> {
    let jobs = (0..count)
        .map(|id| app.encode(Build { id }, None, Default::default()).unwrap())
        .collect();

    memory
        .enqueue(jobs)
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect()
}

pub struct Hold(pub Arc<Notify>);

impl Handler<Build> for Hold {
    async fn handle(&self, _: &mut Cx, _: Build) -> Result<()> {
        self.0.notified().await;

        Ok(())
    }
}

pub fn serial(app: &Arc<Dispatch>) -> Settings {
    Settings {
        limit: 1,
        ..Settings::new(app.clone())
    }
}
