use std::ops::RangeInclusive;

/// Which retained events to deliver to a subscriber, as in `Replay::new(10..=80)`.
#[derive(Clone, Debug)]
#[must_use]
pub struct Replay {
    range: RangeInclusive<u64>,
    finished: bool,
}

impl Replay {
    /// Selects missing deliveries within an inclusive journal range, as in `Replay::new(1..=10)`.
    pub fn new(range: RangeInclusive<u64>) -> Self {
        Self {
            range,
            finished: false,
        }
    }

    /// Queues completed deliveries again as well, with `replay.include_finished()`.
    pub fn include_finished(mut self) -> Self {
        self.finished = true;

        self
    }
}

pub fn range(replay: &Replay) -> (u64, u64, bool) {
    (
        *replay.range.start(),
        (*replay.range.end()).min(i64::MAX as u64),
        replay.finished,
    )
}
