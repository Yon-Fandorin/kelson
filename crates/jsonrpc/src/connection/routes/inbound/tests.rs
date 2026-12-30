use std::{
    pin::Pin,
    sync::Arc,
    task::{Context, Wake, Waker},
};

use tokio::sync::{mpsc, oneshot};

use crate::{
    ConnectionError, Message, RawJson,
    connection::{
        Limits, ReplyMode,
        routes::{Pending, Shared},
    },
    extension,
};

#[tokio::test]
async fn a_refused_resume_sets_the_failure_before_waking_the_caller() {
    // The caller can drop its subscription as soon as the reply wakes it.
    struct Caller(Arc<Shared>);

    impl Wake for Caller {
        fn wake(self: Arc<Self>) {
            self.0.close(ConnectionError::Closed);
        }
    }

    let shared = Arc::new(Shared::new(Limits::default()));
    let (incoming, _messages) = mpsc::channel(1);
    let (reply, mut result) = oneshot::channel();
    let id = shared.allocate().unwrap();
    let pending = Pending::new(reply, ReplyMode::Resume("saved".into()));
    shared.register(id.clone(), pending).unwrap();
    let waker = Waker::from(Arc::new(Caller(Arc::clone(&shared))));
    assert!(
        Pin::new(&mut result)
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );

    let response = Message::Success {
        id,
        result: RawJson::new(&extension::initialize()).unwrap(),
    };
    let routed = shared.route(response, &incoming).await;

    assert!(matches!(routed, Err(ConnectionError::Protocol)));
    assert!(matches!(result.await, Ok(Err(ConnectionError::Protocol))));
    assert!(matches!(shared.failure(), ConnectionError::Protocol));
}

// The application can drop a stream after a message has been given its queue.
#[tokio::test]
async fn a_message_for_a_stream_that_is_just_gone_goes_to_recv() {
    let shared = Shared::new(Limits::default());
    let (stream, messages) = mpsc::channel(1);
    let (reply, _result) = oneshot::channel();
    let id = shared.allocate().unwrap();
    let stream_id = shared
        .register(id, Pending::new(reply, ReplyMode::Stream(stream)))
        .unwrap()
        .unwrap();
    shared.start_plain_stream(&stream_id, 0);
    // The queue is closed while its call is still registered.
    drop(messages);
    let (incoming, mut received) = mpsc::channel(1);
    let notification = Message::Notification {
        method: "a".into(),
        params: None,
    };

    let answer = shared.route(notification, &incoming).await.unwrap();

    assert!(answer.is_none());
    assert!(received.try_recv().is_ok());
}

// A request can still wait to be written after the application has dropped its stream.
#[tokio::test]
async fn a_plain_stream_takes_messages_only_from_its_own_write() {
    let shared = Shared::new(Limits::default());
    let (incoming, mut received) = mpsc::channel(1);
    let open = || {
        let (stream, messages) = mpsc::channel(1);
        let (reply, result) = oneshot::channel();
        let pending = Pending::new(reply, ReplyMode::Stream(stream));
        let id = shared.register(shared.allocate().unwrap(), pending);
        (id.unwrap().unwrap(), messages, result)
    };
    let notify = async || {
        let notification = Message::Notification {
            method: "a".into(),
            params: None,
        };
        let answer = shared.route(notification, &incoming).await.unwrap();
        assert!(answer.is_none());
    };

    let (first, ..) = open();
    shared.start_plain_stream(&first, 0);
    shared.remove_pending(&first);
    let (second, ..) = open();
    shared.remove_pending(&second);
    let (third, mut messages, _result) = open();

    notify().await;
    assert!(received.try_recv().is_ok(), "no request is written yet");
    shared.start_plain_stream(&second, 0);
    notify().await;
    assert!(received.try_recv().is_ok(), "another request is written");
    shared.start_plain_stream(&third, 1);
    notify().await;
    assert!(received.try_recv().is_ok(), "the message was queued before");
    notify().await;
    assert!(messages.try_recv().is_ok());
}
