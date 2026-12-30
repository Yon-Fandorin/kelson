//! Finds the group that handles each command and warns about event version mismatches.

use std::{collections::BTreeSet, sync::Mutex};

use sqlx::{PgConnection, postgres::PgBindIterExt, query_as};

use super::validation;
use crate::{Error, MessageKind, Rejection, Result, store::Entry};

pub async fn destinations(
    db: &mut PgConnection,
    messages: &[Entry],
) -> Result<Vec<Option<String>>> {
    validation::messages(messages)?;

    let rows: Vec<(Option<String>, bool)> = query_as(
        "SELECT (SELECT min(g.name) FROM kelson_message.subscriptions s
                 JOIN kelson_message.groups g ON g.id = s.grp
                 WHERE i.command AND s.topic = i.topic AND s.version = i.version AND s.kind = 'command'
                   AND (i.target IS NULL OR g.name = i.target) HAVING count(*) = 1),
                NOT i.command AND EXISTS (
                    SELECT FROM kelson_message.subscriptions s
                    WHERE s.topic = i.topic AND s.version <> i.version AND s.kind = 'event'
                      AND NOT EXISTS (SELECT FROM kelson_message.subscriptions e
                          WHERE (e.grp, e.topic, e.version, e.kind) = (s.grp, i.topic, i.version, 'event')))
         FROM unnest($1::text[], $2::bigint[], $3::text[], $4::bool[]) WITH ORDINALITY
              i(topic, version, target, command, pos) ORDER BY pos",
    )
    .bind(messages.iter().map(|m| m.meta.topic).bind_iter())
    .bind(messages.iter().map(|m| i64::from(m.meta.version)).bind_iter())
    .bind(messages.iter().map(|m| m.target.as_deref()).bind_iter())
    .bind(messages.iter().map(|m| m.kind == MessageKind::Command).bind_iter())
    .fetch_all(db)
    .await?;

    let mut groups = Vec::with_capacity(messages.len());
    for (m, (group, mismatch)) in messages.iter().zip(rows) {
        if m.kind == MessageKind::Command && group.is_none() {
            let (topic, version) = (m.meta.topic, m.meta.version);
            let hint = match &m.target {
                Some(group) => {
                    format!("start the worker for {topic} v{version} in group {group:?}")
                },
                None => format!(
                    "check that exactly one group handles {topic} v{version}. Start its worker \
                     once before sending or remove extra subscriptions"
                ),
            };

            return Err(Error::from_coded(Rejection::NoHandler).context(hint));
        }

        if mismatch {
            static WARNED: Mutex<BTreeSet<(&str, u32)>> = Mutex::new(BTreeSet::new());
            let (topic, version) = (m.meta.topic, m.meta.version);
            if WARNED
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert((topic, version))
            {
                tracing::warn!(
                    topic,
                    version,
                    "some subscribers only handle other versions"
                );
            }
        }

        groups.push(group);
    }

    Ok(groups)
}

#[cfg(test)]
mod tests;
