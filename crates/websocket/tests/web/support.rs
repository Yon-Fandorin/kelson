use std::time::Duration;

use kelson_websocket::{Connector, WebSocket};
use wasm_bindgen_test::wasm_bindgen_test_configure;
use web_sys::{
    js_sys::{self, Function, Promise, Reflect, futures::JsFuture},
    wasm_bindgen::{JsCast, JsValue},
};

wasm_bindgen_test_configure!(run_in_browser);

const ADDRESS: &str = match option_env!("KELSON_WEB_TEST_ADDRESS") {
    Some(address) => address,
    None => "127.0.0.1:9797",
};

// Time for something that has to happen.
const LIMIT: Duration = Duration::from_secs(10);

pub const MIB: usize = 1024 * 1024;

pub fn url(path: &str) -> String {
    format!("ws://{ADDRESS}{path}")
}

pub async fn connect(path: &str) -> WebSocket {
    connect_with(Connector::default(), path).await
}

pub async fn connect_with(connector: Connector, path: &str) -> WebSocket {
    within(connector.connect(&url(path))).await.unwrap()
}

pub async fn assert_closed(tag: &str) {
    let mut control = connect("/echo").await;
    within(control.send_text(format!("closed/{tag}")))
        .await
        .unwrap();
    let answer = within(control.recv_text()).await.unwrap();

    assert_eq!(
        answer.as_deref(),
        Some("true"),
        "the server did not see {tag} close"
    );
}

pub async fn within<T>(future: impl Future<Output = T>) -> T {
    wait(LIMIT, future).await.expect("timed out")
}

// Returns the output of `future`, or `None` if it takes longer than `limit`.
pub async fn wait<T>(limit: Duration, future: impl Future<Output = T>) -> Option<T> {
    tokio::select! {
        biased;
        output = future => Some(output),
        () = sleep(limit) => None,
    }
}

pub async fn sleep(time: Duration) {
    let milliseconds = JsValue::from(time.as_millis() as u32);
    let timer = Promise::new(&mut |resolve, _| {
        let global = js_sys::global();
        Reflect::get(&global, &"setTimeout".into())
            .unwrap()
            .unchecked_into::<Function>()
            .call2(&global, &resolve, &milliseconds)
            .unwrap();
    });

    JsFuture::from(timer).await.unwrap();
}
