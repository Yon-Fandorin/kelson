use std::{future::pending, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf, duplex, split},
    time::{Instant, sleep},
};

const PIPE_BYTES: usize = 4096;

// Relays up to 1 kB per second in each direction. After the optional delay, the link stalls
// with both ends open.
pub fn slow_link(dies: Option<Duration>) -> (DuplexStream, DuplexStream) {
    let dies = dies.map(|after| Instant::now() + after);
    let (first, first_end) = duplex(PIPE_BYTES);
    let (second, second_end) = duplex(PIPE_BYTES);
    let (from_first, to_first) = split(first_end);
    let (from_second, to_second) = split(second_end);
    tokio::spawn(relay(from_first, to_second, dies));
    tokio::spawn(relay(from_second, to_first, dies));

    (first, second)
}

async fn relay(
    mut from: ReadHalf<DuplexStream>,
    mut to: WriteHalf<DuplexStream>,
    dies: Option<Instant>,
) {
    let mut buffer = [0; 100];
    loop {
        sleep(Duration::from_millis(100)).await;
        let Ok(read @ 1..) = from.read(&mut buffer).await else {
            return;
        };

        // A dead link keeps both ends open and carries nothing more.
        if dies.is_some_and(|dies| Instant::now() >= dies) {
            pending::<()>().await;
        }

        if to.write_all(&buffer[..read]).await.is_err() {
            return;
        }
    }
}
