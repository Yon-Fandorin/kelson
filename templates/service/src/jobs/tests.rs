use kelson_message::{Dispatcher, Status};
use kelson_time::testkit::FakeClock;

use super::*;

#[tokio::test]
async fn report_retries_after_a_temporary_failure() -> Result<()> {
    let clock = FakeClock::new();
    let mut jobs = Dispatcher::with_clock("reports", clock.clone());
    jobs.handle::<BuildReport>(Reports)?;
    let id = jobs.send(BuildReport { account: 7 }).await?;

    let first = jobs.drain().await?;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].status, Status::Failed);
    assert_eq!(first[0].error.as_ref().unwrap().kind, Kind::Unavailable);
    assert!(jobs.drain().await?.is_empty());

    clock.advance(first[0].delay.expect("retry scheduled"))?;
    let retry = jobs.drain().await?;
    assert_eq!(retry.len(), 1);
    assert_eq!(retry[0].meta.id, id);
    assert_eq!(retry[0].meta.attempt, 2);
    assert_eq!(retry[0].status, Status::Succeeded);

    Ok(())
}
