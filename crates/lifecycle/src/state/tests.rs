use std::{
    pin::pin,
    sync::mpsc::{self, RecvTimeoutError},
    task::{Context, Poll, Waker},
    thread,
    time::Duration,
};

use super::State;

#[test]
fn closing_waits_while_a_reservation_is_in_progress() {
    const TIMEOUT: Duration = Duration::from_secs(5);
    const CHECK_WINDOW: Duration = Duration::from_millis(100);

    let state = State::new();
    state.mark_ready();

    let (reserved, reservation_started) = mpsc::channel();
    let (release, continue_reservation) = mpsc::channel();
    let (closing, close_started) = mpsc::channel();
    let (closed, close_finished) = mpsc::channel();
    let (worker_done, worker_finished) = mpsc::channel();

    let worker_state = state.clone();
    let worker = thread::spawn(move || {
        let result = worker_state.admit(|| {
            reserved.send(()).unwrap();
            continue_reservation.recv_timeout(TIMEOUT).unwrap();

            Ok(())
        });

        worker_done.send(result).unwrap();
    });

    reservation_started.recv_timeout(TIMEOUT).unwrap();
    let closing_state = state.clone();
    let closer = thread::spawn(move || {
        closing.send(()).unwrap();
        closing_state.close();
        let poll = pin!(closing_state.wait()).poll(&mut Context::from_waker(Waker::noop()));
        closed.send(poll).unwrap();
    });

    close_started.recv_timeout(TIMEOUT).unwrap();
    let early_close = close_finished.recv_timeout(CHECK_WINDOW);
    release.send(()).unwrap();
    let (permit, ()) = worker_finished.recv_timeout(TIMEOUT).unwrap().unwrap();
    let close_poll = match early_close {
        Ok(_) => panic!("admission closed before the reservation was released"),
        Err(RecvTimeoutError::Timeout) => close_finished.recv_timeout(TIMEOUT).unwrap(),
        Err(error) => panic!("closing failed: {error}"),
    };

    assert_eq!(close_poll, Poll::Pending);
    assert_eq!(state.in_flight(), 1);

    drop(permit);
    assert_eq!(
        pin!(state.wait()).poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(())
    );

    worker.join().unwrap();
    closer.join().unwrap();
}
