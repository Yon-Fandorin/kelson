//! A deprecated message type. The code that the macros write must not warn about it.

#![deny(deprecated)]

use kelson_message::{Event, Message};
use serde::{Deserialize, Serialize};

#[deprecated]
#[derive(Serialize, Deserialize, Event)]
#[event(topic = "old.happened")]
struct Old {
    id: u32,
}

#[test]
#[allow(deprecated)]
fn a_deprecated_message_keeps_its_route() {
    assert_eq!(<Old as Message>::TOPIC, "old.happened");
}
