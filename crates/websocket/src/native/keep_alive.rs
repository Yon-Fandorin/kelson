use std::{
    pin::Pin,
    task::{Context, Poll, ready},
    time::Duration,
};

use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::{Instant, Sleep, sleep_until},
};

use super::stream::{Socket, queue_ping};
use crate::WebSocketError;

// Longest limit that is kept as it is. A much longer one would overflow the clock.
const LONGEST_LIMIT: Duration = Duration::from_secs(30 * 365 * 24 * 60 * 60);

// The end of a silence that is noticed this late was not polled for when it came, so the peer
// may not have been heard.
const PAUSE: Duration = Duration::from_secs(1);

// The silence limit of a connection, and where the current silence stands.
pub struct KeepAlive {
    limit: Duration,
    // When the current silence started.
    since: Instant,
    // When the connection ends, once this silence has been pinged.
    end: Option<Instant>,
    // The peer was pinged again, because the end of this silence was noticed late.
    pinged_again: bool,
    // Fires no later than the next step is due.
    timer: Pin<Box<Sleep>>,
}

// What a silence asks for next.
enum Step {
    Ping,
    GiveUp,
}

impl KeepAlive {
    pub fn new(limit: Duration) -> Self {
        let limit = limit.min(LONGEST_LIMIT);
        let since = Instant::now();

        Self {
            limit,
            since,
            end: None,
            pinged_again: false,
            timer: Box::pin(sleep_until(since + limit / 2)),
        }
    }

    // Starts a new silence, because bytes moved or output began to wait. The timer fires early
    // and then moves on.
    pub fn restart(&mut self) {
        self.since = Instant::now();
        self.end = None;
    }

    fn poll_step(&mut self, cx: &mut Context<'_>) -> Poll<Step> {
        loop {
            ready!(self.timer.as_mut().poll(cx));
            let now = Instant::now();
            let due = self.end.unwrap_or(self.since + self.limit / 2);
            if now < due {
                self.timer.as_mut().reset(due);
                continue;
            }

            // A pause in polling is forgiven once in each silence.
            if self.end.is_some() && (self.pinged_again || now - due < PAUSE) {
                return Poll::Ready(Step::GiveUp);
            }

            // A previous deadline means this is the extra ping after a pause in polling.
            self.pinged_again = self.end.is_some();
            let end = now + (self.limit - self.limit / 2);
            self.end = Some(end);
            self.timer.as_mut().reset(end);

            return Poll::Ready(Step::Ping);
        }
    }
}

// A closing connection still has a deadline, but sending a ping would interrupt the close write.
pub enum Phase {
    Open,
    Closing,
}

// Polls I/O first so bytes ready at the deadline count. Each operation flushes its own
// output, including any queued ping, and sees the original error if that flush fails.
pub fn poll_watch<S: AsyncRead + AsyncWrite + Unpin, T>(
    keep_alive: Option<&mut KeepAlive>,
    socket: &mut Socket<S>,
    cx: &mut Context<'_>,
    phase: Phase,
    mut io: impl FnMut(&mut Socket<S>, &mut Context<'_>) -> Poll<T>,
) -> Poll<Result<T, WebSocketError>> {
    let Some(keep_alive) = keep_alive else {
        return io(socket, cx).map(Ok);
    };

    loop {
        let output = io(socket, cx);
        if socket.get_mut().take_restart() {
            keep_alive.restart();
        }

        if let Poll::Ready(output) = output {
            return Poll::Ready(Ok(output));
        }

        match ready!(keep_alive.poll_step(cx)) {
            Step::Ping if matches!(phase, Phase::Open) => queue_ping(socket, cx)?,
            Step::Ping => {},
            Step::GiveUp => return Poll::Ready(Err(WebSocketError::TimedOut)),
        }
    }
}
