use std::{cell::RefCell, error::Error, pin::pin, rc::Rc};

use futures_util::{SinkExt, poll};
use kelson_websocket::{
    WebSocketError, WebSocketReceiver, WebSocketSender,
    tungstenite::{Message as Frame, protocol::Role},
};
use tokio::io::DuplexStream;
use tokio_tungstenite::WebSocketStream;

use super::{
    gate::{GatedStream, WriteGate, gated_connection, update_gate},
    support::{
        PIPE_BYTES, SERVER_PONG_BYTES, SMALL_LIMIT_BYTES, message_at_small_limit, poll_bounded,
        sample_text, send_pings,
    },
};

// Length of a server's first batch for `message_at_small_limit`: the text frame with its four-byte
// header, then one pong.
pub const FIRST_BATCH_BYTES: usize = 4 + SMALL_LIMIT_BYTES + SERVER_PONG_BYTES;

// Bytes of the late pong that a partial write lets through.
pub const LATE_PONG_SENT_BYTES: usize = 50;

// Runs a server's duplex send of the message from `message_at_small_limit` with writes blocked
// until it has read a first ping, a last ping and a text message. Then unblocks writes, applies
// `change` to the gate and returns the connection with the result of the send.
pub async fn send_until_late_pong(
    change: impl FnOnce(&mut WriteGate),
) -> Result<(SplitConnection, Result<(), WebSocketError>), Box<dyn Error>> {
    let (message, limit) = message_at_small_limit();
    let (socket, mut peer, gate) = gated_connection(Role::Server, limit, PIPE_BYTES).await?;
    let notice = sample_text("after_pings");
    let (mut tx, mut rx) = socket.split();

    gate.borrow_mut().blocked = true;
    let sent = {
        let mut send = pin!(tx.send_text(&message));
        assert!(poll!(send.as_mut()).is_pending());

        send_pings(&mut peer, 2).await?;
        peer.send(Frame::text(notice.clone())).await?;
        assert_eq!(rx.recv_text().await?, Some(notice));
        assert!(poll!(send.as_mut()).is_pending());

        update_gate(&gate, |gate| {
            gate.blocked = false;
            change(gate);
        })?;
        poll_bounded(send.as_mut())
            .await
            .ok_or("send must not wait for the late pong")?
    };

    Ok(((tx, rx, peer, gate), sent))
}

pub type SplitConnection = (
    WebSocketSender<GatedStream>,
    WebSocketReceiver<GatedStream>,
    WebSocketStream<DuplexStream>,
    Rc<RefCell<WriteGate>>,
);
