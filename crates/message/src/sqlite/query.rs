//! Reads journal deliveries in sequence order.

use std::sync::Arc;

use rusqlite::{params, types::Type};

use super::journal::Journal;
use crate::{
    Job, JobQuery, Result, Status,
    journal::{delivery_status, page, state_name, time},
};

impl Journal {
    pub fn jobs(&self, query: &JobQuery) -> Result<Vec<Job>> {
        let Some((group, status_filter, after, limit)) = page(query) else {
            return Ok(Vec::new());
        };

        let state = status_filter.map(state_name);
        let mut stmt = self.db.prepare(
            "SELECT m.id, seq, d.topic, d.version, state, lease, attempt, ready, state = 'blocked',
                (SELECT error FROM failures f WHERE f.grp = d.grp AND f.seq = d.seq
                 ORDER BY attempt DESC LIMIT 1)
             FROM deliveries d JOIN messages m USING(seq)
             WHERE grp = (SELECT id FROM groups WHERE name = ?) AND seq > ? AND state != 'discarded'
               AND (?3 IS NULL OR ?3 = CASE WHEN lease THEN 'running'
                                           WHEN state = 'blocked' THEN 'dead' ELSE state END)
             ORDER BY seq LIMIT ?4",
        )?;
        let rows = stmt.query_map(params![group, after, state, limit], |r| {
            Ok(Job {
                id: r.get(0)?,
                seq: r.get::<_, i64>(1)? as u64,
                group: group.to_owned(),
                topic: r.get(2)?,
                version: r.get(3)?,
                status: status(r.get_ref(4)?.as_str()?, r.get(5)?)?,
                attempt: r.get(6)?,
                ready_at: time(r.get(7)?),
                blocks_key: r.get(8)?,
                last_error: r
                    .get::<_, Option<String>>(9)?
                    .map(|json| {
                        serde_json::from_str(&json).map(Arc::new).map_err(|e| {
                            rusqlite::Error::FromSqlConversionFailure(9, Type::Text, Box::new(e))
                        })
                    })
                    .transpose()?,
            })
        })?;

        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

pub fn status(state: &str, running: bool) -> rusqlite::Result<Status> {
    delivery_status(state, running).ok_or(rusqlite::Error::InvalidQuery)
}
