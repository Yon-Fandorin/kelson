//! Owns the browser socket and its JavaScript event handlers.

use std::{
    cell::RefCell,
    fmt,
    future::poll_fn,
    io,
    rc::{Rc, Weak},
    sync::Arc,
};

use web_sys::{
    Blob, CloseEvent, MessageEvent, WebSocket as BrowserSocket,
    js_sys::JsString,
    wasm_bindgen::{JsCast, JsValue, closure::Closure},
};

use super::{
    events::{Events, update},
    queue::Message,
};
use crate::WebSocketError;

pub struct Connection {
    pub socket: BrowserSocket,
    pub events: RefCell<Events>,
    pub limit: usize,
    _on_open: Closure<dyn FnMut()>,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_close: Closure<dyn FnMut(CloseEvent)>,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The public handles print this name in their derived output.
        f.debug_struct("Socket")
            .field("limit", &self.limit)
            .finish_non_exhaustive()
    }
}

impl Connection {
    pub async fn open(url: &str, limit: usize) -> Result<Rc<Self>, WebSocketError> {
        // A JavaScript exception can quote the entire URL.
        let socket = BrowserSocket::new(url)
            .map_err(|_| WebSocketError::Connect(Arc::new(io::ErrorKind::InvalidInput.into())))?;
        let connection = Rc::new_cyclic(|weak| Self::attach(socket, limit, weak));
        poll_fn(|cx| connection.events.borrow_mut().poll_open(cx)).await?;

        Ok(connection)
    }

    fn attach(socket: BrowserSocket, limit: usize, connection: &Weak<Self>) -> Self {
        let on_open = Closure::<dyn FnMut()>::new({
            let connection = connection.clone();
            move || {
                if let Some(connection) = connection.upgrade() {
                    update(&connection.events, |events| events.open = true);
                }
            }
        });
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new({
            let connection = connection.clone();
            move |event: MessageEvent| {
                if let Some(connection) = connection.upgrade() {
                    let message = incoming(&event.data(), limit);
                    update(&connection.events, |events| events.push(message, limit));
                    if connection.events.borrow().ended() {
                        connection.socket.set_onmessage(None);
                        let _ = connection.socket.close();
                    }
                }
            }
        });
        // An error event has no cause and is always followed by a close event.
        let on_close = Closure::<dyn FnMut(CloseEvent)>::new({
            let connection = connection.clone();
            move |event: CloseEvent| {
                if let Some(connection) = connection.upgrade() {
                    update(&connection.events, |events| {
                        events.close(event.was_clean(), event.code())
                    });
                }
            }
        });

        socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));

        Self {
            socket,
            events: RefCell::default(),
            limit,
            _on_open: on_open,
            _on_message: on_message,
            _on_close: on_close,
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.socket.set_onopen(None);
        self.socket.set_onmessage(None);
        self.socket.set_onclose(None);
        let _ = self.socket.close();
    }
}

fn incoming(data: &JsValue, limit: usize) -> Result<Message, WebSocketError> {
    if let Some(text) = data.dyn_ref::<JsString>() {
        // A UTF-16 code unit needs at least one UTF-8 byte.
        if text.length() as usize <= limit {
            let text = String::from(text);
            if text.len() <= limit {
                return Ok(Message::Text(text));
            }
        }
    } else if let Some(blob) = data.dyn_ref::<Blob>()
        && blob.size() <= limit as f64
    {
        return Ok(Message::Binary);
    }

    Err(WebSocketError::MessageTooLarge)
}
