//! Sets WebSocket frame and buffer limits from the message limit.

use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

const WRITE_BUFFER_EXTRA_BYTES: usize = 64 * 1024;

// Ping, pong and close payloads can hold up to 125 bytes.
const CONTROL_PAYLOAD_BYTES: usize = 125;

// A masked control frame adds two header bytes and four mask bytes.
const MAX_CONTROL_FRAME_BYTES: usize = CONTROL_PAYLOAD_BYTES + 2 + 4;

pub fn config(bytes: usize) -> WebSocketConfig {
    let defaults = WebSocketConfig::default();

    defaults
        // Cap the default at the message limit to stay below the write buffer maximum.
        // Keep a full control frame buffered so flushing the close reply reports write errors.
        .write_buffer_size(
            defaults
                .write_buffer_size
                .min(bytes)
                .max(MAX_CONTROL_FRAME_BYTES),
        )
        // Leave room past the message limit for the frame header and automatic control replies,
        // so unwritten text does not defer the close reply.
        .max_write_buffer_size(bytes + WRITE_BUFFER_EXTRA_BYTES)
        .max_message_size(Some(bytes))
        .max_frame_size(Some(bytes.max(CONTROL_PAYLOAD_BYTES)))
}
