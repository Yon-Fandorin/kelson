//! One thread owns the connection. Only committed replies leave the thread.

use std::{
    mem,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{Receiver, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

use rusqlite::{Connection, Transaction, TransactionBehavior};
use tokio::sync::Notify;

use super::{
    error::{locked, unavailable},
    journal::{Clock, Journal},
    request::{Policy, Request},
    space::Monitor,
    storage::Directory,
};
#[cfg(test)]
use crate::Error;
use crate::{Result, journal::MAX_BYTES};

const MAX_REQUESTS: usize = 128;

pub struct Writer {
    journal: Journal,
    directory: Directory,
    space: Monitor,
    commits: i64,
}

impl Writer {
    pub fn open(
        path: &Path,
        create: bool,
        clock: Clock,
        low_space: Arc<AtomicBool>,
        minimum: Option<u64>,
    ) -> Result<Self> {
        let directory = Directory::open(path, create)?;
        let db = directory.connect()?;
        let journal = Journal {
            db,
            clock: clock.into(),
            low_space,
            #[cfg(test)]
            fail_commit: Default::default(),
            warned: Default::default(),
        };

        let tx = journal.db.unchecked_transaction()?;
        journal.recover()?;
        tx.commit()?;
        let commits = number(&journal.db)?;

        Ok(Self {
            journal,
            directory,
            space: Monitor::new(path, minimum),
            commits,
        })
    }

    pub fn run(mut self, rx: Receiver<Request>, changed: &Notify) {
        let mut queue = Vec::new();
        loop {
            let wait = self.space.check(&self.journal.low_space);
            if queue.is_empty() {
                match rx.recv_timeout(wait) {
                    Ok(first) => queue.push(first),
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }

            let before = self.commits;
            let mut applied = 0;
            if let Err(error) = self.write(&mut queue, &rx, &mut applied) {
                // Reclamation runs alone. Its caller decides whether to try again.
                if queue
                    .first()
                    .is_some_and(|r| matches!(r.policy, Policy::Reclaim))
                {
                    queue.remove(0).job.respond(Some(error));
                    continue;
                }

                if locked(&error) {
                    expire_waiters(&mut queue, &rx);
                    continue;
                }

                tracing::error!(%error, "reopening the journal to check the last commit");
                drop(self.journal.db);
                let last;
                (self.journal.db, last) = reconnect(&self.directory, &mut queue, &rx);
                if last != self.commits + 1 {
                    for request in queue.extract_if(.., |r| matches!(r.policy, Policy::Started)) {
                        request
                            .job
                            .respond(Some(unavailable("journal operation rolled back")));
                    }

                    thread::sleep(Duration::from_millis(100));
                    expire_waiters(&mut queue, &rx);
                    // A full disk can prevent a result from committing until pruning frees space.
                    if let Some(index) =
                        queue.iter().position(|r| matches!(r.policy, Policy::Prune))
                    {
                        queue[..=index].rotate_right(1);
                    }

                    continue;
                }

                self.commits = last;
            }

            if self.commits != before {
                changed.notify_waiters();
            }

            for request in queue.drain(..applied) {
                request.job.respond(None);
            }
        }
    }

    fn write(
        &mut self,
        queue: &mut Vec<Request>,
        rx: &Receiver<Request>,
        applied: &mut usize,
    ) -> Result<()> {
        let db = &self.journal.db;
        let first = queue.first().map(|r| &r.policy);
        let isolated = first.is_some_and(Policy::isolated);
        if isolated && self.journal.low_space.load(Relaxed) {
            // Pruning can still free space, but moving pages would only grow a pinned WAL.
            let complete = checkpoint(db);
            if matches!(first, Some(Policy::Reclaim)) && !complete? {
                return Err(unavailable("journal checkpoint is incomplete"));
            }
        }

        let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
        let before = db.total_changes();
        let mut bytes = 0;
        while *applied < MAX_REQUESTS {
            // Include work arriving during SQL execution without delaying an idle commit.
            if *applied == queue.len() {
                let Ok(next) = rx.try_recv() else { break };
                queue.push(next);
            }

            let request = &mut queue[*applied];
            if request.policy.isolated() != isolated
                || (*applied > 0 && bytes + request.bytes > MAX_BYTES)
            {
                break;
            }

            if let Policy::New(gate) = &request.policy {
                if let Some(error) = gate.rejection() {
                    queue.remove(*applied).job.respond(Some(error));
                    continue;
                }

                if !gate.take() {
                    queue.remove(*applied);
                    continue;
                }

                request.policy = Policy::Started;
            }

            bytes += request.bytes;
            request.job.apply(&self.journal)?;
            *applied += 1;
            if isolated {
                break;
            }
        }

        let changed = before != db.total_changes();
        if changed {
            db.prepare_cached("UPDATE journal SET commits = commits + 1")?
                .execute([])?;
        }

        #[cfg(test)]
        if changed && let Some(saved) = self.journal.fail_commit.take() {
            if saved {
                tx.commit()?;
            }

            return Err(Error::msg("simulated failure during commit"));
        }

        tx.commit()?;
        self.commits += i64::from(changed);

        Ok(())
    }
}

fn checkpoint(db: &Connection) -> rusqlite::Result<bool> {
    db.query_one("PRAGMA wal_checkpoint", [], |row| {
        let busy: bool = row.get(0)?;
        let frames: i64 = row.get(1)?;
        let copied: i64 = row.get(2)?;

        Ok(!busy && copied == frames)
    })
}

fn expire_waiters(queue: &mut Vec<Request>, rx: &Receiver<Request>) {
    queue.extend(rx.try_iter());
    for request in mem::take(queue) {
        if let Policy::New(gate) = &request.policy
            && let Some(error) = gate.rejection()
        {
            request.job.respond(Some(error));
        } else {
            queue.push(request);
        }
    }
}

fn reconnect(
    directory: &Directory,
    queue: &mut Vec<Request>,
    rx: &Receiver<Request>,
) -> (Connection, i64) {
    loop {
        match directory.connect().and_then(|db| {
            let last = number(&db)?;

            Ok((db, last))
        }) {
            Ok(reopened) => return reopened,
            Err(error) => {
                tracing::warn!(%error, "waiting to recover the journal");
                thread::sleep(Duration::from_secs(1));
                expire_waiters(queue, rx);
            },
        }
    }
}

fn number(db: &Connection) -> Result<i64> {
    Ok(db.query_one("SELECT commits FROM journal", [], |row| row.get(0))?)
}
