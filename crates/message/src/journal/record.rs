//! Records committed journal entries in the dispatcher's history.

use crate::{
    Queue, history,
    store::{Accepted, Commit, Entry, Finish, Outcome, Stored, Submit},
};

// Record history after commit, even when the caller drops its future.
pub fn record_submission(request: &Submit, accepted: Accepted) -> Accepted {
    if let Accepted::Inserted(receipts) = &accepted {
        let messages = match request {
            Submit::New { messages, .. } | Submit::FollowUp(messages) => messages,
        };

        record(messages, receipts);
    }

    accepted
}

impl Finish {
    pub fn outputs(&self) -> &[Entry] {
        match &self.outcome {
            Outcome::Succeeded(messages) => messages,
            _ => &[],
        }
    }

    pub fn record_outputs(&self, commit: &Commit) {
        if let Commit::Stored { outputs, .. } = commit {
            record(self.outputs(), outputs);
        }
    }
}

fn record(messages: &[Entry], receipts: &[Stored]) {
    for (message, receipt) in messages.iter().zip(receipts) {
        if message.history.is_some() {
            history::record_entry(message.clone(), Queue::Journal, receipt.seq);
        }
    }
}
