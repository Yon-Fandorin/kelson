use kelson_message::{CancelDecision, Dispatcher, Result, SendOptions, Status};
use tokio::time;

use super::fixture::{Build, Reports, SECOND, build};

#[tokio::test(start_paused = true)]
async fn scheduling_deadlines_and_cancellation_apply_before_invocation() -> Result<()> {
    let mut app = Dispatcher::new("reports");
    app.handle::<Build>(Reports)?;
    let log = app.record_history()?;
    let mut cx = app.cx();
    let now = app.wall_time();

    let id = cx.send_with(
        build(4),
        SendOptions::new().after(SECOND).expires_after(2 * SECOND),
    )?;
    let skipped = cx.send_at(build(5), now + SECOND)?;
    let expired = cx.send_with(build(6), SendOptions::new().expires_at(now))?;
    assert!(
        cx.send_with(build(7), SendOptions::new().at(now).expires_at(now))
            .is_err()
    );

    let first = cx.outbox().next().unwrap();
    assert_eq!(first.visible_at(), Some(first.meta.time + SECOND));
    assert_eq!(first.expires_at(), Some(first.meta.time + 2 * SECOND));

    cx.commit().await?;
    assert_eq!(app.cx().cancel(skipped).await?, CancelDecision::Cancelled);
    let done = app.drain().await?;

    assert_eq!(done.len(), 1);
    assert_eq!(done[0].meta.id, expired);
    assert_eq!(done[0].status, Status::Expired);

    time::advance(SECOND).await;
    assert_eq!(app.drain().await?[0].meta.id, id);
    assert_eq!(log.entries()[0].meta.seq, Some(1));
    assert_eq!(app.cancel(id).await?, CancelDecision::TooLate);

    Ok(())
}
