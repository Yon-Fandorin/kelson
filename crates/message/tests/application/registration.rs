use kelson_message::{
    DeliveryPolicy, Dispatcher, Kind, MAX_PAYLOAD, Result, Submission, lifecycle::Lifecycle,
};

use super::fixture::{Build, Read, Reports, Started, build};

#[tokio::test]
async fn registration_and_partial_batches_stop_at_the_application_boundary() -> Result<()> {
    let mut app = Dispatcher::new("reports");
    assert_eq!(app.send(build(4)).await.unwrap_err().kind(), Kind::NotFound);

    app.set_application_group("build")?;
    app.handle::<Build>(Reports)?;
    assert_eq!(
        app.handle::<Build>(Reports).unwrap_err().kind(),
        Kind::AlreadyExists
    );

    let log = app.record_history()?;
    let mut cx = app.cx();
    assert!(app.record_history().is_err());

    let mut large = build(4);
    large.note = "a".repeat(MAX_PAYLOAD);
    assert!(cx.send_all([build(5), large]).is_err());
    assert_eq!(cx.outbox().count(), 0);

    let id = cx.send(build(6))?;
    assert_eq!(cx.outbox().next().unwrap().queue(), None);
    assert_eq!(app.status(id).await?, None);

    drop(cx);
    assert!(app.drain().await?.is_empty());
    assert!(app.record_history().is_err());
    assert!(log.entries().is_empty());

    assert_eq!(
        app.submit_once(build(4), Submission::new("report", "4"))
            .await
            .unwrap_err()
            .kind(),
        Kind::FailedPrecondition
    );

    Ok(())
}

#[tokio::test]
async fn an_immediate_event_closes_registration_even_if_the_context_is_dropped() -> Result<()> {
    let mut app = Dispatcher::new("reports");
    app.cx().publish(Started)?;

    assert_eq!(
        app.record_history().unwrap_err().kind(),
        Kind::FailedPrecondition
    );

    Ok(())
}

#[tokio::test]
async fn configuration_errors_identify_the_conflict_and_recovery() -> Result<()> {
    let mut app = Dispatcher::new("reports");
    let service = Lifecycle::new();
    app.lifecycle(service.handle())?;
    app.set_application_group("finance")?;
    app.handle::<Build>(Reports)?;
    app.handle::<Read>(Reports)?;

    for (error, name) in [
        (app.lifecycle(service.handle()).unwrap_err(), "lifecycle"),
        (
            app.set_policy::<Build>(DeliveryPolicy::default())
                .unwrap_err(),
            "set_policy",
        ),
        (
            app.set_application_group("new").unwrap_err(),
            "set_application_group",
        ),
    ] {
        assert!(error.to_string().contains(name));
    }

    for (error, name) in [
        (app.handle::<Build>(Reports).unwrap_err(), "report.build"),
        (app.handle::<Read>(Reports).unwrap_err(), "report.read"),
    ] {
        let detail = error.to_string();
        for value in ["finance", name, "1"] {
            assert!(detail.contains(value), "{detail}");
        }
    }

    let error = app.worker().await?.concurrency(0).run().await.unwrap_err();
    assert!(error.to_string().contains("concurrency"));

    Ok(())
}
