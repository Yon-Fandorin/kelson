//! Checks submission keys and command limits and acquires the locks needed by `append::insert`.

use sqlx::{PgConnection, query, query_as, query_scalar};
use uuid::Uuid;

use super::{
    append::{insert, key},
    destination::destinations,
    lock,
};
use crate::{
    Error, Kind, MessageKind, Result,
    store::{Accepted, Entry, Stored, SubmissionKey, Submit},
};

pub async fn submit(db: &mut PgConnection, request: &Submit) -> Result<Accepted> {
    let (messages, once, max_outstanding) = match request {
        Submit::New {
            messages,
            once,
            max_outstanding,
        } if once.is_some() || max_outstanding.is_some() => (messages, once, max_outstanding),
        Submit::New { messages, .. } | Submit::FollowUp(messages) => {
            lock(db, messages, None).await?;

            return append_locked(db, messages).await.map(Accepted::Inserted);
        },
    };

    if !matches!(messages.as_slice(), [m] if m.kind == MessageKind::Command) {
        return Err(Error::from_kind(Kind::InvalidArgument).context("expected one command"));
    }

    if let Some(key) = once
        && let Some(id) = existing(db, key).await?
    {
        return Ok(Accepted::Existing(id));
    }

    lock_topics(db, messages).await?;
    let groups = destinations(db, messages).await?;
    if let (Some(limit), [Some(group)]) = (max_outstanding, groups.as_slice())
        && let Ok(offset) = i64::try_from(limit.get() - 1)
    {
        let number = lock::hash(&[group.as_bytes()]);
        lock::acquire(db, lock::GROUP, vec![number], false).await?;
        let full: bool = query_scalar(
            "SELECT EXISTS(SELECT FROM kelson_message.deliveries
             WHERE grp = (SELECT id FROM kelson_message.groups WHERE name = $1)
               AND finished IS NULL AND kind = 'command' LIMIT 1 OFFSET $2)",
        )
        .bind(group)
        .bind(offset)
        .fetch_one(&mut *db)
        .await?;
        if full {
            return Err(
                Error::from_kind(Kind::Unavailable).context("outstanding command limit reached")
            );
        }
    }

    lock::lock(db, messages.iter().filter_map(key)).await?;
    let stored = insert(db, messages, &groups).await?;
    if let (Some(key), [item]) = (once, stored.as_slice()) {
        query("INSERT INTO kelson_message.submissions(seq, scope, key, fingerprint) VALUES ($1,$2,$3,$4)")
            .bind(i64::try_from(item.seq)?)
            .bind(&key.scope)
            .bind(key.key.as_bytes())
            .bind(&key.fingerprint)
            .execute(db)
            .await?;
    }

    Ok(Accepted::Inserted(stored))
}

async fn existing(db: &mut PgConnection, key: &SubmissionKey) -> Result<Option<Uuid>> {
    if key.scope.contains('\0') {
        return Err(
            Error::from_kind(Kind::InvalidArgument).context("submission scope contains NUL")
        );
    }

    let number = lock::hash(&[key.scope.as_bytes(), key.key.as_bytes()]);
    lock::acquire(db, lock::SUBMISSION, vec![number], false).await?;
    let saved: Option<(Uuid, Option<Vec<u8>>)> = query_as(
        "SELECT id, fingerprint FROM kelson_message.submissions s JOIN kelson_message.messages USING(seq)
         WHERE scope = $1 AND s.key = $2",
    )
    .bind(&key.scope)
    .bind(key.key.as_bytes())
    .fetch_optional(db)
    .await?;

    match saved {
        None => Ok(None),
        Some((id, value)) if value == key.fingerprint => Ok(Some(id)),
        Some(_) => {
            Err(Error::from_kind(Kind::AlreadyExists).context("submission fingerprint mismatch"))
        },
    }
}

// Lock topics first, then take the input and output keys in a single ordered pass.
pub async fn lock(db: &mut PgConnection, messages: &[Entry], input: Option<&[u8]>) -> Result<()> {
    lock_topics(db, messages).await?;

    lock::lock(db, messages.iter().filter_map(key).chain(input)).await
}

async fn lock_topics(db: &mut PgConnection, messages: &[Entry]) -> Result<()> {
    let topics = messages.iter().map(|m| (m.meta.topic, m.meta.version));

    lock::topics(db, topics, true).await
}

pub async fn append_locked(db: &mut PgConnection, messages: &[Entry]) -> Result<Vec<Stored>> {
    if messages.is_empty() {
        return Ok(vec![]);
    }

    let groups = destinations(db, messages).await?;

    insert(db, messages, &groups).await
}

#[cfg(test)]
mod tests;
