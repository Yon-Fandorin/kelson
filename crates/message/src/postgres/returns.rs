//! Returns leases in order and acknowledges flushes after earlier returns finish.

use sqlx::{PgConnection, query};
use tokio::sync::{mpsc, oneshot};

use super::{attached::Attached, lease::maintain, write::Policy};
use crate::{Result, store::Lease};

pub enum Return {
    Lease(Lease),
    Flush(oneshot::Sender<()>),
}

impl Attached {
    // Send-only processes never start a lease task.
    pub fn returns(&self) -> &mpsc::UnboundedSender<Return> {
        self.returns.get_or_init(|| {
            let (tx, mut rx) = mpsc::unbounded_channel();
            let store = self.store.clone();
            let shared = self.shared.clone();
            tokio::spawn(async move {
                let drain = async {
                    while let Some(request) = rx.recv().await {
                        match request {
                            Return::Lease(lease) => {
                                if let Err(error) = shared
                                    .write(|| store.worker(), Policy::Worker(None), &lease, release)
                                    .await
                                {
                                    tracing::warn!(
                                        target: "kelson_message::postgres::attached",
                                        %error,
                                        "could not return journal lease"
                                    );
                                }

                                shared.changed.notify_one();
                            },
                            Return::Flush(tx) => drop(tx.send(())),
                        }
                    }
                };

                tokio::select! {
                    () = drain => {},
                    () = maintain(&store, &shared) => {},
                }
            });

            tx
        })
    }
}

async fn release(db: &mut PgConnection, lease: &Lease) -> Result<()> {
    query(
        "UPDATE kelson_message.deliveries SET lease_until=CASE WHEN cancel THEN clock_timestamp() END
         WHERE grp=(SELECT id FROM kelson_message.groups WHERE name=$1)
           AND seq=$2 AND run=$3 AND lease_until>clock_timestamp()",
    )
    .bind(&lease.group)
    .bind(i64::try_from(lease.seq)?)
    .bind(i64::try_from(lease.run)?)
    .execute(db)
    .await?;

    Ok(())
}
