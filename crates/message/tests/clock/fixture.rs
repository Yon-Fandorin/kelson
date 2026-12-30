//! A clock with fixed wall time and a command that advances it during encoding.

use std::{
    future::Future,
    pin::Pin,
    result::Result as StdResult,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use kelson_message::{Clock, Command, Cx, Handler, Result};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeStruct};
use tokio::sync::Notify;

#[derive(Debug)]
pub struct Manual {
    origin: Instant,
    seconds: AtomicU32,
    tick: Notify,
    pub hourly: Notify,
}

impl Manual {
    pub fn start() -> Arc<Self> {
        Arc::new(Self {
            origin: Instant::now(),
            seconds: AtomicU32::new(0),
            tick: Notify::new(),
            hourly: Notify::new(),
        })
    }

    pub fn advance(&self, seconds: u32) {
        self.seconds.fetch_add(seconds, Ordering::Relaxed);
        self.tick.notify_waiters();
    }
}

impl Clock for Manual {
    fn wall_time(&self) -> SystemTime {
        UNIX_EPOCH
    }

    fn now(&self) -> Instant {
        self.origin + Duration::from_secs(self.seconds.load(Ordering::Relaxed).into())
    }

    fn sleep_until(&self, deadline: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            if deadline == self.origin + Duration::from_hours(1) {
                self.hourly.notify_one();
            }

            loop {
                let tick = self.tick.notified();
                if self.now() >= deadline {
                    return;
                }

                tick.await;
            }
        })
    }
}

#[derive(Command, Deserialize)]
#[command(topic = "report.slow")]
pub struct Slow {
    #[serde(skip)]
    pub clock: Option<Arc<Manual>>,
}

impl Serialize for Slow {
    fn serialize<S: Serializer>(&self, serializer: S) -> StdResult<S::Ok, S::Error> {
        if let Some(clock) = &self.clock {
            clock.advance(5);
        }

        serializer.serialize_struct("Slow", 0)?.end()
    }
}

pub struct Reports;

impl Handler<Slow> for Reports {
    async fn handle(&self, _: &mut Cx, _: Slow) -> Result<()> {
        Ok(())
    }
}
