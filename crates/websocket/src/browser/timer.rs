//! Asynchronous delays in browser windows and workers.

use web_sys::{
    js_sys::{Function, Promise, futures::JsFuture},
    wasm_bindgen::prelude,
};

#[prelude::wasm_bindgen(wasm_bindgen = web_sys::wasm_bindgen)]
extern "C" {
    // The function of the global object, since a worker has no `window`.
    #[wasm_bindgen(js_name = setTimeout)]
    fn set_timeout(handler: &Function, milliseconds: i32);
}

pub async fn sleep(milliseconds: i32) {
    let timer = Promise::new(&mut |resolve, _| set_timeout(&resolve, milliseconds));
    let _ = JsFuture::from(timer).await;
}
