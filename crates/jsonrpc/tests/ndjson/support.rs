use std::time::Duration;

use kelson_jsonrpc::Message;

pub const TIMEOUT: Duration = Duration::from_secs(5);

pub fn notification() -> Message {
    Message::Notification {
        method: "ready".into(),
        params: None,
    }
}

pub fn framed_message() -> Vec<u8> {
    let mut line = br#"{"jsonrpc":"2.0","method":"ready"}"#.to_vec();
    line.push(b'\n');

    line
}
