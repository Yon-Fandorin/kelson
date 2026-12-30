use std::time::UNIX_EPOCH;

use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

use super::*;
use crate::Command;

#[derive(Command, Serialize, Deserialize)]
#[command(topic = "report/build%", version = 2)]
struct Build(u64);

fn envelope<M: Message>(body: &[u8]) -> Envelope {
    let id = Uuid::from_u128(1);

    Envelope {
        meta: Meta {
            id,
            source: "local".into(),
            topic: M::TOPIC,
            version: M::VERSION,
            key: None,
            seq: Some(1),
            time: UNIX_EPOCH,
            correlation_id: id,
            causation_id: None,
            attempt: 1,
        },
        kind: M::KIND,
        message_type: Some(TypeId::of::<M>()),
        queue: None,
        visible_at: None,
        expires_at: None,
        body: body.into(),
    }
}

#[test]
fn an_invalid_body_stays_out_of_the_error_record() {
    let entry = envelope::<Build>(br#""private""#);
    let Err(error) = entry.decode::<Build>() else {
        panic!("a string cannot decode as a number");
    };

    assert_eq!(error.kind(), Kind::InvalidArgument);
    assert!(!format!("{:?}", error.to_record()).contains("private"));
}

#[derive(Command, Serialize)]
#[command(topic = "report.unread")]
struct Unread;

impl<'de> Deserialize<'de> for Unread {
    fn deserialize<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Ok(Self)
    }
}

impl Drop for Unread {
    fn drop(&mut self) {
        panic!("faulty message destructor");
    }
}

#[test]
fn a_faulty_destructor_cannot_replace_a_trailing_input_error() {
    let entry = envelope::<Unread>(b"null");

    assert!(matches!(entry.decode::<Unread>(), Err(e) if e.kind() == Kind::InvalidArgument));
}
