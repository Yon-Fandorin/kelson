//! Claims ready heads for free slots and finds when the next one is due.

use std::time::Duration;

use sqlx::{PgConnection, Row, postgres::PgBindIterExt, query, query_as};

use super::{decode::decode, finish, lease::TTL, lock};
use crate::{
    Result,
    journal::{Unreadable, stored_kind},
    store::{Claim, Lease, Slots},
};

const MAX_CLAIMS: usize = 16;

pub async fn take(
    db: &mut PgConnection,
    slots: &[Slots],
    total: usize,
) -> Result<(Vec<Claim>, Vec<Unreadable>)> {
    let mut claimed = Vec::new();
    let mut unreadable = Vec::new();
    let (n, ready, _) = schedule(db, slots, true).await?;
    let mut busy = Vec::new();
    let limit = total.min(MAX_CLAIMS);

    for i in ready {
        let slot = &slots[i as usize - 1];
        let mut left = slot.available.min(limit - claimed.len());
        while left > 0 {
            let rows = query(
                "WITH picked AS MATERIALIZED (
                    SELECT grp,seq FROM kelson_message.deliveries
                    WHERE grp=(SELECT id FROM kelson_message.groups WHERE name=$1)
                      AND kind=$2 AND topic=$3 AND version=$4 AND head AND finished IS NULL
                      AND lease_until IS NULL AND state <> 'blocked'
                      AND ready <= $5 AND (expires IS NULL OR expires > $5)
                    ORDER BY ready,seq LIMIT $6 FOR UPDATE SKIP LOCKED
                 ), jobs AS (
                    UPDATE kelson_message.deliveries d SET run=d.run+1, pinned=true,
                        lease_until=clock_timestamp()+make_interval(secs => $7)
                    FROM picked p WHERE (d.grp,d.seq)=(p.grp,p.seq) RETURNING d.*
                 )
                 SELECT j.grp,j.key AS ordering_key,j.run,j.attempt,j.stops,
                        m.seq,m.id,m.kind,m.source,m.topic,m.version,m.key,m.correlation_id,
                        m.causation_id,m.created,m.appended,m.visible,m.expires,m.crc,m.body
                 FROM jobs j JOIN kelson_message.messages m USING(seq) ORDER BY j.ready,j.seq",
            )
            .bind(&slot.group)
            .bind(stored_kind(slot.kind)?)
            .bind(slot.topic)
            .bind(i64::from(slot.version))
            .bind(n)
            .bind(left as i64)
            .bind(TTL.as_secs_f64())
            .fetch_all(&mut *db)
            .await?;

            let mut refill = false;
            for row in rows {
                let seq: i64 = row.try_get("seq")?;
                let run: i64 = row.try_get("run")?;
                let message = match decode(&row, &slot.group, Some(slot)) {
                    Ok(message) => message,
                    Err(error) => {
                        let grp = row.try_get("grp")?;
                        if let Some(key) = row.try_get::<Option<&[u8]>, _>("ordering_key")?
                            && !lock::try_lock(db, key).await?
                        {
                            // The holder may be waiting for our row, so leave it for a later scan.
                            busy.push((grp, seq));
                        } else {
                            finish::end(db, grp, seq, n, "dead", Some(error.to_record())).await?;
                            unreadable.push(Unreadable::new(&slot.group, seq, &error));
                        }

                        refill = true;
                        continue;
                    },
                };

                claimed.push(Claim {
                    route: slot.route,
                    lease: Lease {
                        group: slot.group.clone(),
                        seq: seq.try_into()?,
                        run: run.try_into()?,
                    },
                    message,
                    interruptions: row.try_get::<i64, _>("stops")?.try_into()?,
                    signals: None,
                });

                left -= 1;
            }

            if !refill {
                break;
            }
        }
    }

    for (grp, seq) in busy {
        query("UPDATE kelson_message.deliveries SET lease_until=NULL WHERE grp=$1 AND seq=$2")
            .bind(grp)
            .bind(seq)
            .execute(&mut *db)
            .await?;
    }

    Ok((claimed, unreadable))
}

// Check all routes in one round trip, preserving the scheduler's order for claims.
async fn schedule(
    db: &mut PgConnection,
    slots: &[Slots],
    claiming: bool,
) -> Result<(i64, Vec<i64>, Option<i64>)> {
    let kinds = slots.iter().map(|s| stored_kind(s.kind));

    Ok(query_as(
        "WITH t AS (SELECT (extract(epoch FROM statement_timestamp()) * 1000000000)::bigint AS n),
         routes AS (
            SELECT r.i, d.at FROM unnest($1::text[], $2::text[], $3::text[], $4::bigint[])
            WITH ORDINALITY r(name,kind,topic,version,i) JOIN kelson_message.groups g ON g.name=r.name
            CROSS JOIN LATERAL (
                SELECT min(ready) AS at FROM kelson_message.deliveries
                 WHERE grp=g.id AND kind=r.kind AND topic=r.topic AND version=r.version
                   AND head AND lease_until IS NULL AND finished IS NULL AND state <> 'blocked'
                   AND (NOT $5 OR expires IS NULL OR expires > (SELECT n FROM t))
            ) d
         )
         SELECT n, ARRAY(SELECT i FROM routes WHERE at <= n ORDER BY i),
                CASE WHEN NOT $5 THEN least(
                    (SELECT min(at) FROM routes),
                    (SELECT min(expires) FROM kelson_message.deliveries
                      WHERE finished IS NULL AND lease_until IS NULL AND state <> 'blocked'),
                    (SELECT (extract(epoch FROM min(lease_until))*1000000000)::bigint
                      FROM kelson_message.deliveries WHERE lease_until IS NOT NULL))
                END FROM t",
    )
    .bind(slots.iter().map(|s| (s.available > 0).then_some(s.group.as_str())).bind_iter())
    .bind(kinds.collect::<Result<Vec<_>>>()?)
    .bind(slots.iter().map(|s| s.topic).bind_iter())
    .bind(slots.iter().map(|s| i64::from(s.version)).bind_iter())
    .bind(claiming)
    .fetch_one(db)
    .await?)
}

pub async fn next_ready(db: &mut PgConnection, slots: &[Slots]) -> Result<Option<Duration>> {
    let (n, _, next) = schedule(db, slots, false).await?;

    // Overdue heads can be locked or corrupt. Let their owners make progress before polling again.
    Ok(next.map(|at| {
        if at <= n {
            Duration::from_millis(100)
        } else {
            Duration::from_nanos(at.saturating_sub(n) as u64)
        }
    }))
}
