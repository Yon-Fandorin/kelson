//! Starts the SQLite writer and waits for it to open the journal.

use std::{
    path::{self, Path},
    sync::{
        Arc,
        atomic::AtomicBool,
        mpsc::{self, Sender},
    },
    thread,
};

use tokio::sync::{Notify, oneshot};

use super::{journal::Clock, request::Request, writer::Writer};
use crate::Result;

pub struct Started {
    pub tx: Sender<Request>,
    #[cfg(test)]
    pub thread: Arc<thread::JoinHandle<()>>,
    pub changed: Arc<Notify>,
    #[cfg(test)]
    pub low_space: Arc<AtomicBool>,
}

pub async fn launch(
    path: &Path,
    create: bool,
    clock: Clock,
    minimum: Option<u64>,
) -> Result<Started> {
    let path = path::absolute(path)?;
    let (tx, rx) = mpsc::channel();
    let (ready, opened) = oneshot::channel();
    let low_space = Arc::new(AtomicBool::new(false));
    let pressure = low_space.clone();
    let changed = Arc::new(Notify::new());
    let wake = changed.clone();
    let _thread = thread::Builder::new()
        .name("kelson-sqlite".into())
        .spawn(
            move || match Writer::open(&path, create, clock, pressure, minimum) {
                Ok(writer) => {
                    if ready.send(Ok(())).is_ok() {
                        writer.run(rx, &wake);
                    }
                },
                Err(error) => {
                    let _ = ready.send(Err(error));
                },
            },
        )?;

    opened.await??;

    Ok(Started {
        tx,
        #[cfg(test)]
        thread: Arc::new(_thread),
        changed,
        #[cfg(test)]
        low_space,
    })
}
