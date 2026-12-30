//! Reads a page of deliveries with each job's latest failure.

use std::sync::Arc;

use sqlx::{PgConnection, Row, query};

use super::{error::refused, validation};
use crate::{
    Job, JobQuery, Result,
    journal::{delivery_status, page, state_name, time},
};

const JOBS: &str = "SELECT (SELECT id FROM kelson_message.messages m WHERE m.seq = d.seq) AS id,
            d.seq, d.topic, d.version, status, attempt, ready, state = 'blocked' AS blocks_key,
            (SELECT error FROM kelson_message.failures f WHERE f.grp = d.grp AND f.seq = d.seq
             ORDER BY attempt DESC LIMIT 1) AS last_error
     FROM (
         SELECT grp, seq, topic, version, attempt, ready, state,
                CASE WHEN lease_until > clock_timestamp() THEN 'running'
                     WHEN state = 'blocked' THEN 'dead' ELSE state END AS status
         FROM kelson_message.deliveries
         WHERE grp = (SELECT id FROM kelson_message.groups WHERE name = $1)
           AND seq > $2 AND state <> 'discarded'
     ) d
     WHERE $3::text IS NULL OR status = $3
     ORDER BY d.seq LIMIT $4";

pub async fn jobs(db: &mut PgConnection, request: &JobQuery) -> Result<Vec<Job>> {
    let Some((group, filter, after, limit)) = page(request) else {
        return Ok(Vec::new());
    };

    validation::name(group)?;

    query(JOBS)
        .bind(group)
        .bind(after)
        .bind(filter.map(state_name))
        .bind(i64::from(limit))
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|row| {
            let name: &str = row.try_get("status")?;
            let status = delivery_status(name, name == "running")
                .ok_or_else(|| refused("unknown delivery state"))?;

            Ok(Job {
                id: row.try_get("id")?,
                seq: row.try_get::<i64, _>("seq")? as u64,
                group: group.to_owned(),
                topic: row.try_get("topic")?,
                version: row.try_get::<i64, _>("version")? as u32,
                status,
                attempt: row.try_get::<i64, _>("attempt")? as u32,
                ready_at: time(row.try_get("ready")?),
                blocks_key: row.try_get("blocks_key")?,
                last_error: row
                    .try_get::<Option<&str>, _>("last_error")?
                    .map(serde_json::from_str)
                    .transpose()?
                    .map(Arc::new),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
