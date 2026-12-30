//! Tracks deliveries by topic. Only heads and unordered jobs enter a ready index.

use std::{
    collections::{BTreeSet, HashMap},
    time::{Instant, SystemTime},
};

use super::{
    commands::Commands,
    line::Lines,
    ready::{Now, Ready},
};
use crate::{
    CancelDecision, CommandId, Delivery, Error, MessageKind, Meta, Ordering, Queue, Rejection,
    Result, Status, rejection,
    store::{Claim, Entry, Lease, Outcome, ReadyAt, Slots},
};

type Topic = (&'static str, u32);

#[derive(Default)]
pub struct Group {
    jobs: HashMap<u64, Job>,
    lines: Lines,
    routes: HashMap<Topic, Subscription>,
    expires: BTreeSet<(SystemTime, u64)>,
}

struct Subscription {
    kind: MessageKind,
    ordering: Ordering,
    ready: Ready,
}

struct Job {
    ordering: Ordering,
    message: Entry,
    order: SystemTime,
    due: Option<ReadyAt>,
    status: Status,
    run: u64,
    execution: Execution,
}

#[derive(PartialEq)]
enum Execution {
    Idle,
    Running,
    Forwarding,
}

impl Job {
    fn topic(&self) -> Topic {
        (self.message.meta.topic, self.message.meta.version)
    }

    fn key(&self) -> Option<&str> {
        match self.ordering {
            Ordering::Key => self.message.meta.key.as_deref(),
            Ordering::None => None,
        }
    }

    fn owns(&self, lease: &Lease) -> bool {
        self.execution != Execution::Idle && self.run == lease.run
    }

    fn expired(&self, now: Now) -> bool {
        self.message.expires_at.is_some_and(|at| at <= now.wall)
    }
}

impl Group {
    pub fn register(
        &mut self,
        topic: &'static str,
        version: u32,
        kind: MessageKind,
        ordering: Ordering,
    ) {
        self.routes.insert(
            (topic, version),
            Subscription {
                kind,
                ordering,
                ready: Ready::default(),
            },
        );
    }

    pub fn accepts(&self, meta: &Meta, kind: MessageKind) -> bool {
        self.routes
            .get(&(meta.topic, meta.version))
            .is_some_and(|route| route.kind == kind)
    }

    pub fn status(&self, seq: u64) -> Option<Status> {
        let job = self.jobs.get(&seq)?;

        Some(
            if job.execution != Execution::Idle && job.status != Status::Cancelled {
                Status::Running
            } else {
                job.status
            },
        )
    }

    pub fn insert(&mut self, seq: u64, message: Entry, appended: SystemTime) {
        let Some(subscription) = self.routes.get(&(message.meta.topic, message.meta.version))
        else {
            return;
        };

        let due = message.visible_at;
        let order = due.map_or(appended, |at| appended.max(at.wall));
        if let Some(end) = message.expires_at {
            self.expires.insert((end, seq));
        }

        let job = Job {
            ordering: subscription.ordering,
            message,
            order,
            due,
            status: Status::Pending,
            run: 0,
            execution: Execution::Idle,
        };

        let (head, displaced) = self.lines.join(job.key(), job.order, seq);
        if let Some(prior) = displaced {
            self.hide(prior);
        }

        self.jobs.insert(seq, job);
        if head {
            self.show(seq);
        }
    }

    fn show(&mut self, seq: u64) {
        if let Some(job) = self.jobs.get(&seq)
            && let Some(route) = self.routes.get_mut(&job.topic())
        {
            route.ready.insert(seq, job.due);
        }
    }

    fn hide(&mut self, seq: u64) {
        if let Some(job) = self.jobs.get(&seq)
            && let Some(route) = self.routes.get_mut(&job.topic())
        {
            route.ready.remove(seq, job.due);
        }
    }

    pub fn claim(&mut self, slot: &Slots, total: usize, now: Now, claims: &mut Vec<Claim>) {
        let Some(route) = self
            .routes
            .get_mut(&(slot.topic, slot.version))
            .filter(|route| route.kind == slot.kind)
        else {
            return;
        };

        for _ in 0..slot.available.min(total - claims.len()) {
            let Some(seq) = route.ready.first(now) else {
                break;
            };

            let Some(job) = self.jobs.get_mut(&seq) else {
                break;
            };

            route.ready.remove(seq, job.due.take());
            if let Some(at) = job.message.expires_at {
                self.expires.remove(&(at, seq));
            }

            if job.run == 0
                && let Some(key) = job.key()
            {
                self.lines.claim(key, job.order, seq);
            }

            job.execution = Execution::Running;
            job.run += 1;
            claims.push(Claim {
                route: slot.route,
                lease: Lease {
                    group: slot.group.clone(),
                    seq,
                    run: job.run,
                },
                message: job.message.clone(),
                interruptions: 0,
                signals: None,
            });
        }
    }

    // Delivery to the journal cannot be recalled once the writer has the outputs.
    pub fn begin_forward(&mut self, lease: &Lease, now: Now) -> bool {
        let Some(job) = self.jobs.get_mut(&lease.seq).filter(|job| job.owns(lease)) else {
            return false;
        };

        if job.status == Status::Cancelled || job.expired(now) {
            return false;
        }

        job.execution = Execution::Forwarding;

        true
    }

    pub fn finish(
        &mut self,
        lease: &Lease,
        outcome: Outcome,
        block_key: bool,
        now: Now,
        commands: &mut Commands,
    ) -> Result<Option<(Status, Vec<Entry>, bool)>> {
        let seq = lease.seq;
        let Some(job) = self.jobs.get_mut(&seq).filter(|job| job.owns(lease)) else {
            return Ok(None);
        };

        let outcome = if job.status == Status::Cancelled {
            Outcome::Cancelled
        } else if job.execution != Execution::Forwarding && job.expired(now) {
            Outcome::Expired
        } else {
            outcome
        };

        let mut outputs = Vec::new();
        let status = match outcome {
            Outcome::Succeeded(messages) => {
                outputs = messages;

                Status::Succeeded
            },
            Outcome::Retry { delay, .. } | Outcome::Snoozed(delay) => {
                job.due = Some(ReadyAt {
                    wall: now
                        .wall
                        .checked_add(delay)
                        .ok_or_else(|| Error::msg("retry time overflow"))?,
                    monotonic: now.mono.checked_add(delay),
                });
                job.status = if matches!(outcome, Outcome::Retry { .. }) {
                    job.message.meta.attempt += 1;

                    Status::Failed
                } else {
                    Status::Snoozed
                };

                let status = job.status;
                self.release(lease, commands);

                return Ok(Some((status, outputs, false)));
            },
            Outcome::Dead { .. } if block_key && job.key().is_some() => {
                job.execution = Execution::Idle;
                job.status = Status::Dead;

                return Ok(Some((Status::Dead, outputs, true)));
            },
            Outcome::Dead { .. } => Status::Dead,
            Outcome::Cancelled => Status::Cancelled,
            Outcome::Expired => Status::Expired,
        };

        self.end(seq, status, commands);

        Ok(Some((status, outputs, false)))
    }

    pub fn release(&mut self, lease: &Lease, commands: &mut Commands) {
        let seq = lease.seq;
        let Some(job) = self.jobs.get_mut(&seq).filter(|job| job.owns(lease)) else {
            return;
        };

        if job.execution == Execution::Forwarding {
            return;
        }

        if job.status == Status::Cancelled {
            self.end(seq, Status::Cancelled, commands);
            return;
        }

        job.execution = Execution::Idle;
        if let Some(end) = job.message.expires_at {
            self.expires.insert((end, seq));
        }

        self.show(seq);
    }

    pub fn cancel(
        &mut self,
        seq: u64,
        now: Now,
        commands: &mut Commands,
    ) -> Result<CancelDecision> {
        let job = self
            .jobs
            .get_mut(&seq)
            .ok_or_else(|| Error::msg("unknown command"))?;
        if job.status == Status::Cancelled {
            return Ok(CancelDecision::AlreadyRequested);
        }

        if job.status == Status::Dead || job.execution == Execution::Forwarding {
            return Ok(CancelDecision::TooLate);
        }

        if job.execution == Execution::Running {
            job.status = Status::Cancelled;

            return Ok(CancelDecision::Requested);
        }

        if job.expired(now) {
            self.end(seq, Status::Expired, commands);

            return Ok(CancelDecision::TooLate);
        }

        self.end(seq, Status::Cancelled, commands);

        Ok(CancelDecision::Cancelled)
    }

    pub fn release_dead(
        &mut self,
        name: &str,
        id: CommandId,
        commands: &mut Commands,
    ) -> Result<()> {
        match self.jobs.iter().find(|(_, job)| job.message.meta.id == id) {
            Some((&seq, job)) if job.status == Status::Dead => {
                self.end(seq, Status::Dead, commands);

                Ok(())
            },
            None if !commands.finished.contains_key(&id) => Err(rejection::missing(name, id)),
            _ => Err(Error::from_coded(Rejection::NotBlocked)),
        }
    }

    fn end(&mut self, seq: u64, status: Status, commands: &mut Commands) -> Option<Meta> {
        let job = self.jobs.remove(&seq)?;
        if let Some(end) = job.message.expires_at {
            self.expires.remove(&(end, seq));
        }

        if job.execution == Execution::Idle
            && let Some(route) = self.routes.get_mut(&job.topic())
        {
            route.ready.remove(seq, job.due);
        }

        if let Some(key) = job.key()
            && let Some(next) = self.lines.leave(key, job.order, seq, job.run)
        {
            self.show(next);
        }

        if job.message.target.is_some() {
            commands.end(job.message.meta.id, status);
        }

        Some(job.message.meta)
    }

    pub fn expire(
        &mut self,
        name: &str,
        now: Now,
        commands: &mut Commands,
        expired: &mut Vec<Delivery>,
    ) {
        while let Some(&(at, seq)) = self.expires.first() {
            if at > now.wall {
                break;
            }

            if let Some(meta) = self.end(seq, Status::Expired, commands) {
                expired.push(Delivery {
                    queue: Queue::Memory,
                    meta,
                    group: name.to_owned(),
                    status: Status::Expired,
                    delay: None,
                    retry: None,
                    error: None,
                });
            }
        }
    }

    pub fn expiry(&self) -> Option<SystemTime> {
        self.expires.first().map(|entry| entry.0)
    }

    pub fn next_ready(
        &self,
        slot: &Slots,
        wall: &mut Option<SystemTime>,
        mono: &mut Option<Instant>,
    ) {
        if let Some(route) = self
            .routes
            .get(&(slot.topic, slot.version))
            .filter(|route| route.kind == slot.kind)
        {
            route.ready.next(wall, mono);
        }
    }
}
