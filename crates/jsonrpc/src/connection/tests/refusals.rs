//! Tests how much space refusals may take while waiting for the peer to read.

use tokio::time::timeout;

use super::support::{BUDGET, LIMIT, TEXT, connect_with};
use crate::{
    ConnectionError, Id, Message,
    connection::{Limits, ReplyMode},
};

#[tokio::test]
async fn refusals_wait_apart_from_a_full_receive_buffer() {
    timeout(LIMIT, async {
        let limits = Limits {
            receive_buffer_bytes: BUDGET,
            ..Limits::default()
        };
        // The small pipe holds the refusals back while the peer still sends.
        let (_connection, mut peer) = connect_with(limits, 64);
        for id in [1, 2, 3, 4, 5] {
            peer.request(id, TEXT).await;
        }

        for id in [3, 4, 5] {
            assert_eq!(peer.refused().await, Id::Number(id.into()));
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn queued_refusals_count_the_escaped_bytes_of_the_id() {
    timeout(LIMIT, async {
        for character in ["x", "\u{1}"] {
            let limits = Limits {
                receive_buffer_capacity: 1,
                receive_buffer_bytes: 8 * TEXT,
                ..Limits::default()
            };
            let (connection, mut peer) = connect_with(limits, 64);
            let probe = connection
                .send_request("probe", None, ReplyMode::Call)
                .await
                .unwrap();
            let probe_id = peer.called().await;
            peer.request(0, 0).await;
            // One refusal blocks the pipe. Escaping the repeated character in each of the
            // next two IDs takes six times as many bytes for the control character.
            for n in 1..=3 {
                peer.send(Message::Request {
                    id: Id::String(format!("{n}{}", character.repeat(TEXT))),
                    method: "a".into(),
                    params: None,
                })
                .await;
            }

            peer.reply(probe_id).await;

            let result = probe.reply().await;
            if character == "x" {
                result.unwrap();
            } else {
                assert!(
                    matches!(result, Err(ConnectionError::Overflow)),
                    "{result:?}"
                );
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_peer_that_reads_no_large_refusals_loses_the_connection() {
    timeout(LIMIT, async {
        let limits = Limits {
            receive_buffer_capacity: 1,
            receive_buffer_bytes: BUDGET,
            ..Limits::default()
        };
        // The peer never reads, and the small pipe soon holds the refusals back.
        let (connection, mut peer) = connect_with(limits, 64);
        // Far fewer refusals follow than can wait by their number.
        for n in 0..8 {
            let request = Message::Request {
                id: Id::String(format!("{n}{}", "x".repeat(TEXT))),
                method: "a".into(),
                params: None,
            };
            if peer.writer.send(&request).await.is_err() {
                break;
            }
        }

        let result = connection.request("probe", None, ReplyMode::Call).await;
        assert!(
            matches!(result, Err(ConnectionError::Overflow)),
            "{result:?}"
        );
    })
    .await
    .unwrap();
}
