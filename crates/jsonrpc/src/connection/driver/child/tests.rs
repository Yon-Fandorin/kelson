use std::{
    io,
    pin::{Pin, pin},
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{
    io::{DuplexStream, duplex},
    runtime::Handle,
    sync::watch,
    time::timeout,
};

use super::observe_exit;
use crate::{
    Message, NdjsonReader, NdjsonWriter, RawJson,
    connection::{Limits, Session},
};

#[tokio::test]
async fn wait_error_preserves_the_final_reply() {
    timeout(Duration::from_secs(5), async {
        let (reader, peer_writer) = duplex(4096);
        let (peer_reader, writer) = duplex(4096);
        let mut peer_reader = NdjsonReader::new(peer_reader);
        let mut peer_writer = NdjsonWriter::new(peer_writer);

        let (status, receiver) = watch::channel(None);
        let mut connection = Session::start(
            &Handle::current(),
            Limits::default(),
            move |driver| async move {
                let mut drive = pin!(driver.ndjson(reader, writer, false, Default::default()));

                // Buffer both replies before polling the driver again.
                for reply in replies_to_requests(drive.as_mut(), &mut peer_reader, 2).await {
                    peer_writer.send(&reply).await.unwrap();
                }

                drop(peer_writer);
                let wait = async { Err(io::Error::other("wait failed")) };
                observe_exit(wait, drive, &status).await;

                status.borrow().as_ref().unwrap().result().map(Some)
            },
        );
        connection.child_status = Some(receiver);
        let client = connection.into_connection();

        let (first, second) = tokio::join!(
            client.call::<Value>("first", ()),
            client.call::<Value>("second", ())
        );
        assert_eq!(first.unwrap(), json!("first reply"));
        assert_eq!(second.unwrap(), json!("second reply"));
        assert_eq!(
            client.wait_child().await.unwrap_err().to_string(),
            "wait failed"
        );
        assert_eq!(
            client.shutdown().await.unwrap_err().to_string(),
            "wait failed"
        );
    })
    .await
    .unwrap();
}

// Polls `drive` only until the peer has read `count` requests. Returns, for each
// request, a success reply whose result names the method.
async fn replies_to_requests(
    mut drive: Pin<&mut impl Future<Output = ()>>,
    peer_reader: &mut NdjsonReader<DuplexStream>,
    count: usize,
) -> Vec<Message> {
    let mut replies = Vec::new();

    while replies.len() < count {
        let request = tokio::select! {
            () = &mut drive => panic!("driver finished before the request"),
            request = peer_reader.recv() => request.unwrap(),
        };

        let Some(Message::Request { id, method, .. }) = request else {
            panic!("expected request");
        };

        replies.push(Message::Success {
            id,
            result: RawJson::new(&format!("{method} reply")).unwrap(),
        });
    }

    replies
}
