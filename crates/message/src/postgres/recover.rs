//! Returns abandoned work to its line and ends expired work, whatever the free capacity.

use sqlx::{PgConnection, Row, query, query_as};

use super::{decode::decode, finish, lock};
use crate::{
    Delivery, Queue, Result, Status,
    journal::{Unreadable, stored_kind},
    store::Slots,
};

// Keep LIMIT 128 literal in RECOVER so the planner knows the page size when choosing indexes.
const PAGE: usize = 128;

// Keep the two partial indexes usable even when most deliveries have finished.
pub const RECOVER: &str = "
    SELECT grp,seq,key,(extract(epoch FROM statement_timestamp()) * 1000000000)::bigint
      FROM kelson_message.deliveries WHERE (grp,seq)>($1,$2) AND lease_until <= statement_timestamp()
    UNION ALL
    SELECT grp,seq,key,(extract(epoch FROM statement_timestamp()) * 1000000000)::bigint
      FROM kelson_message.deliveries WHERE (grp,seq)>($1,$2)
       AND lease_until IS NULL AND finished IS NULL AND state <> 'blocked'
       AND expires <= (extract(epoch FROM statement_timestamp()) * 1000000000)::bigint
    ORDER BY grp,seq LIMIT 128";

pub struct Recovery {
    pub expired: Vec<Delivery>,
    pub unreadable: Vec<Unreadable>,
    pub next: Option<(i64, i64)>,
}

// Page past busy keys too, so a blocked first page cannot starve the rest.
pub async fn recover(
    db: &mut PgConnection,
    slots: &[Slots],
    after: (i64, i64),
) -> Result<Recovery> {
    let rows: Vec<(i64, i64, Option<Vec<u8>>, i64)> = query_as(RECOVER)
        .bind(after.0)
        .bind(after.1)
        .fetch_all(&mut *db)
        .await?;
    let next = rows.get(PAGE - 1).map(|(g, s, ..)| (*g, *s));
    let mut expired = Vec::new();
    let mut unreadable = Vec::new();
    for (grp, seq, key, n) in rows {
        if let Some(key) = key.as_deref()
            && !lock::try_lock(db, key).await?
        {
            continue;
        }

        let Some(row) = query(
            "SELECT g.name,d.cancel,d.attempt,d.expires <= $4 AS elapsed,
                    m.seq,m.id,m.kind,m.source,m.topic,m.version,m.key,m.correlation_id,
                    m.causation_id,m.created,m.appended,m.visible,m.expires,m.crc,m.body
             FROM kelson_message.deliveries d JOIN kelson_message.groups g ON g.id=d.grp
             JOIN kelson_message.messages m USING(seq)
             WHERE d.grp=$1 AND d.seq=$2 AND d.key IS NOT DISTINCT FROM $3
               AND d.finished IS NULL AND d.state <> 'blocked'
               AND (d.lease_until <= clock_timestamp() OR
                    (d.lease_until IS NULL AND d.expires <= $4))
             FOR NO KEY UPDATE OF d SKIP LOCKED",
        )
        .bind(grp)
        .bind(seq)
        .bind(key)
        .bind(n)
        .fetch_optional(&mut *db)
        .await?
        else {
            continue;
        };

        if row.try_get("cancel")? {
            finish::end(db, grp, seq, n, "cancelled", None).await?;
        } else if row.try_get::<Option<bool>, _>("elapsed")? == Some(true) {
            let group: String = row.try_get("name")?;
            let topic = row.try_get("topic")?;
            let version = row.try_get::<i64, _>("version")?.try_into()?;
            let stored: &str = row.try_get("kind")?;
            let slot = slots.iter().find(|s| {
                s.matches(&group, topic, version) && stored_kind(s.kind).ok() == Some(stored)
            });

            let message = match decode(&row, &group, slot) {
                Ok(message) => message,
                Err(error) => {
                    finish::end(db, grp, seq, n, "dead", Some(error.to_record())).await?;
                    unreadable.push(Unreadable::new(&group, seq, &error));

                    continue;
                },
            };

            finish::end(db, grp, seq, n, "expired", None).await?;
            if slot.is_some() {
                expired.push(Delivery {
                    queue: Queue::Journal,
                    meta: message.meta,
                    group,
                    status: Status::Expired,
                    delay: None,
                    retry: None,
                    error: None,
                });
            } else {
                tracing::debug!(id=%message.meta.id, %group, %topic, version, "unrequested delivery expired");
            }
        } else {
            query(
                "UPDATE kelson_message.deliveries SET lease_until=NULL, stops=least(stops+1,4294967295)
                 WHERE grp=$1 AND seq=$2",
            )
            .bind(grp)
            .bind(seq)
            .execute(&mut *db)
            .await?;
        }
    }

    Ok(Recovery {
        expired,
        unreadable,
        next,
    })
}
