use std::thread;

use kelson_error::{Error as ResponseError, Kind};
use kelson_telemetry::Config;

use super::steps::{init, report};

struct LastLog;

impl Drop for LastLog {
    fn drop(&mut self) {
        tracing::warn!("thread exit");
        tracing::debug!(
            target: "kelson::error",
            { error.code = "shop.exit", error.kind = "not_found", transport = "http" }, "exit"
        );
    }
}

pub fn log_during_teardown(config: Config) {
    thread_local! {
        static LAST: LastLog = const { LastLog };
    }

    let handle = init(config).unwrap();
    let remote = tracing::info_span!("remote worker");
    thread::spawn(move || {
        LAST.with(|_| ());
        drop(remote.enter());
    })
    .join()
    .unwrap();

    for span in [true, false] {
        thread::spawn(move || {
            LAST.with(|_| ());
            if span {
                drop(tracing::debug_span!("work"));
            } else {
                tracing::info!("alive");
            }
        })
        .join()
        .unwrap();
    }

    // A filtered report can be the first use of the SDK context on a thread.
    handle.set_level("off").unwrap();
    thread::spawn(|| {
        LAST.with(|_| ());
        report(ResponseError::from_kind(Kind::NotFound), "http");
    })
    .join()
    .unwrap();

    // The first visible log must protect its own buffer even if the SDK
    // context was already in use before this destructor was registered.
    let worker = handle.clone();
    thread::spawn(move || {
        report(ResponseError::from_kind(Kind::NotFound), "http");
        LAST.with(|_| ());
        worker.set_level("info").unwrap();
        tracing::info!("logging resumed");
    })
    .join()
    .unwrap();

    handle.shutdown().unwrap();
}
