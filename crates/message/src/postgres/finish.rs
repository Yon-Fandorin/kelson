//! Settles one delivery and its durable outputs in the caller's transaction.

use std::sync::Arc;

use sqlx::{Connection, PgConnection, query, query_as};

use super::{line, submit, transaction::now};
use crate::{
    ErrorRecord, Kind, Result, Status,
    journal::{after, effective, failure},
    store::{Commit, Finish, Outcome},
};

// The caller must roll back handler work unless this returns a stored success.
pub async fn settle(db: &mut PgConnection, result: &Finish) -> Result<Commit> {
    let lease = &result.lease;
    let (Ok(seq), Ok(run)) = (i64::try_from(lease.seq), i64::try_from(lease.run)) else {
        return Ok(Commit::Lost);
    };

    let candidate: Option<(i64, Option<Vec<u8>>)> = query_as(
        "SELECT grp, key FROM kelson_message.deliveries
         WHERE grp=(SELECT id FROM kelson_message.groups WHERE name=$1)
           AND seq=$2 AND run=$3 AND lease_until > clock_timestamp()",
    )
    .bind(&lease.group)
    .bind(seq)
    .bind(run)
    .fetch_optional(&mut *db)
    .await?;
    let Some((grp, key)) = candidate else {
        return Ok(Commit::Lost);
    };

    let messages = result.outputs();
    submit::lock(db, messages, key.as_deref()).await?;

    let row: Option<(i64, bool, Option<i64>)> = query_as(
        "SELECT attempt, cancel, expires FROM kelson_message.deliveries
         WHERE grp=$1 AND seq=$2 AND run=$3 AND head AND finished IS NULL
           AND lease_until > clock_timestamp() FOR UPDATE",
    )
    .bind(grp)
    .bind(seq)
    .bind(run)
    .fetch_optional(&mut *db)
    .await?;
    let Some((attempt, cancel, expires)) = row else {
        return Ok(Commit::Lost);
    };

    let mut n = now(db).await?;
    let mut replacement = None;
    let mut outcome = &result.outcome;
    let rejected;
    if !messages.is_empty() && expires.is_none_or(|at| at > n) {
        let mut tx = db.begin().await?;
        match submit::append_locked(&mut tx, messages).await {
            Ok(outputs) => {
                n = now(&mut tx).await?;
                if expires.is_some_and(|at| at <= n) {
                    tx.rollback().await?;
                } else {
                    if !complete(&mut tx, grp, seq, run, n, "done", None).await? {
                        tx.rollback().await?;

                        return Ok(Commit::Lost);
                    }

                    tx.commit().await?;
                    if let Some(key) = key {
                        line::promote(db, grp, &key).await?;
                    }

                    return Ok(Commit::Stored {
                        status: Status::Succeeded,
                        blocks_key: false,
                        replacement: None,
                        outputs,
                    });
                }
            },
            Err(error)
                if !error.is::<sqlx::Error>()
                    && matches!(
                        error.kind(),
                        Kind::AlreadyExists | Kind::InvalidArgument | Kind::FailedPrecondition
                    ) =>
            {
                tx.rollback().await?;
                n = now(db).await?;
                let error = Arc::new(error.to_record());
                replacement = Some(error.clone());
                rejected = Outcome::Dead { error };
                outcome = &rejected;
            },
            Err(error) => return Err(error),
        }
    }

    let outcome = effective(outcome, cancel, expires.is_some_and(|at| at <= n));
    let mut detail = None;
    let mut ready = None;
    let (status, state) = match outcome {
        Outcome::Succeeded(_) => (Status::Succeeded, "done"),
        Outcome::Cancelled => (Status::Cancelled, "cancelled"),
        Outcome::Expired => (Status::Expired, "expired"),
        Outcome::Snoozed(delay) => {
            ready = Some(after(n, *delay));
            (Status::Snoozed, "snoozed")
        },
        Outcome::Retry { error, .. } | Outcome::Dead { error } => {
            let (record, retry) = failure(outcome, error, attempt, n, &mut replacement)?;
            detail = Some(record);
            ready = retry;
            if ready.is_some() {
                (Status::Failed, "failed")
            } else if result.block_key && key.is_some() {
                (Status::Dead, "blocked")
            } else {
                (Status::Dead, "dead")
            }
        },
    };

    if !complete(db, grp, seq, run, n, state, ready).await? {
        return Ok(Commit::Lost);
    }

    if let Some(detail) = detail {
        record(db, grp, seq, attempt, n, ready, &detail).await?;
    }

    if ready.is_none()
        && state != "blocked"
        && let Some(key) = key
    {
        line::promote(db, grp, &key).await?;
    }

    Ok(Commit::Stored {
        status,
        blocks_key: state == "blocked",
        replacement: replacement.filter(|_| status == Status::Dead),
        outputs: Vec::new(),
    })
}

async fn complete(
    db: &mut PgConnection,
    grp: i64,
    seq: i64,
    run: i64,
    n: i64,
    state: &str,
    ready: Option<i64>,
) -> Result<bool> {
    let keep = ready.is_some() || state == "blocked";
    let updated = query(
        "UPDATE kelson_message.deliveries SET state=$5, lease_until=NULL, cancel=false,
                stops=0, head=$7, pinned=$7, finished=CASE WHEN $7 THEN NULL ELSE $4 END,
                ready=CASE WHEN $6::bigint IS NULL THEN ready ELSE greatest($6,
                    (SELECT visible FROM kelson_message.messages WHERE seq=$2)) END,
                attempt=attempt + ($5='failed')::int
              WHERE grp=$1 AND seq=$2 AND run=$3 AND head AND finished IS NULL
                AND lease_until > clock_timestamp()
                AND ($5 IN ('expired','cancelled') OR expires IS NULL OR expires>$4)",
    )
    .bind(grp)
    .bind(seq)
    .bind(run)
    .bind(n)
    .bind(state)
    .bind(ready)
    .bind(keep)
    .execute(db)
    .await?;

    Ok(updated.rows_affected() == 1)
}

async fn record(
    db: &mut PgConnection,
    grp: i64,
    seq: i64,
    attempt: i64,
    n: i64,
    retry: Option<i64>,
    error: &str,
) -> Result<()> {
    query(
        "INSERT INTO kelson_message.failures(grp,seq,attempt,at,retry,error)
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(grp)
    .bind(seq)
    .bind(attempt)
    .bind(n)
    .bind(retry)
    .bind(error)
    .execute(db)
    .await?;

    Ok(())
}

// The caller holds the key and the delivery row, including for non-head expirations.
pub async fn end(
    db: &mut PgConnection,
    grp: i64,
    seq: i64,
    n: i64,
    state: &str,
    error: Option<ErrorRecord>,
) -> Result<()> {
    let (key, attempt): (Option<Vec<u8>>, i64) = query_as(
        "UPDATE kelson_message.deliveries SET head=false, pinned=false, lease_until=NULL,
                cancel=false, stops=0, finished=$3, state=$4 WHERE grp=$1 AND seq=$2
         RETURNING key, attempt",
    )
    .bind(grp)
    .bind(seq)
    .bind(n)
    .bind(state)
    .fetch_one(&mut *db)
    .await?;

    if let Some(error) = error {
        let detail = serde_json::to_string(&error)?;
        record(db, grp, seq, attempt, n, None, &detail).await?;
    }

    if let Some(key) = key {
        line::promote(db, grp, &key).await?;
    }

    Ok(())
}
