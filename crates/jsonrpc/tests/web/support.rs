use std::{io, time::Duration};

use kelson_jsonrpc::{
    Connection, ConnectionBuilder, ConnectionError, Incoming,
    websocket::{self, WebSocketError},
};
use serde_json::Value;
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

#[derive(serde::Serialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Note {
    Tell(Vec<String>),
    Big(Vec<String>),
    AskMe,
    Close,
    Drop,
    Text(Vec<String>),
    Binary,
}

pub fn url(path: &str) -> String {
    format!("ws://{ADDRESS}{path}")
}

pub async fn connect(path: &str) -> Connection {
    connect_with(Connection::builder(), path).await
}

pub async fn connect_with(builder: ConnectionBuilder, path: &str) -> Connection {
    let socket = within(websocket::connect(&url(path))).await.unwrap();

    builder.build_from_websocket(socket).unwrap()
}

// Asks the server on another connection whether the connection to a path ending in `/tag` has
// closed.
pub async fn assert_closed(tag: &str) {
    let control = connect("/rpc").await;
    let closed: bool = within(control.call("closed", [tag])).await.unwrap();

    assert!(closed, "the server did not see {tag} close");
}

pub fn assert_io(error: &ConnectionError, kind: io::ErrorKind) {
    let ConnectionError::WebSocket(WebSocketError::Io(source)) = error else {
        panic!("{error:?}");
    };

    assert_eq!(source.kind(), kind, "{error:?}");
}

pub fn method_and_params(message: Incoming) -> (String, Value) {
    let (Incoming::Request { method, params, .. } | Incoming::Notification { method, params }) =
        message;

    let params = params.map_or(Value::Null, |params| params.parse().unwrap());

    (method, params)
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
