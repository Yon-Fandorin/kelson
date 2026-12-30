use kelson::{
    http::{
        Http,
        axum::{
            body::{Body, Bytes, to_bytes},
            http::{Method, Request, Response},
        },
        tower::ServiceExt,
    },
    lifecycle::Lifecycle,
};
use kelson_error::testkit::assert_problem;
use kelson_time::testkit::FakeClock;

use super::*;
use crate::jobs::Reports;

async fn request(router: &Router, method: Method, path: &str) -> Response<Bytes> {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();

    Response::from_parts(parts, to_bytes(body, 4096).await.unwrap())
}

#[tokio::test]
async fn accepted_id_tracks_the_submitted_report() -> Result<()> {
    let clock = FakeClock::new();
    let mut jobs = Dispatcher::with_clock("reports", clock.clone());
    jobs.handle::<BuildReport>(Reports)?;
    let history = jobs.record_history()?;
    let router = routes(jobs.clone());

    let response = request(&router, Method::POST, "/reports/7").await;
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let id = CommandId::try_parse(std::str::from_utf8(response.body()).unwrap()).unwrap();
    let entries = history.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].meta.id, id);
    assert_eq!(entries[0].decode::<BuildReport>()?.account, 7);

    let path = format!("/jobs/{id}");
    assert!(jobs.drain().await?.is_empty());
    let pending = request(&router, Method::GET, &path).await;
    assert_eq!(pending.status(), StatusCode::OK);
    assert_eq!(pending.body(), "pending");

    clock.advance(REPORT_DELAY)?;
    let first = jobs.drain().await?;
    assert_eq!(
        request(&router, Method::GET, &path).await.body(),
        "retrying"
    );
    clock.advance(first[0].delay.unwrap())?;
    jobs.drain().await?;
    let done = request(&router, Method::GET, &path).await;
    assert_eq!(done.status(), StatusCode::OK);
    assert_eq!(done.body(), "succeeded");

    Ok(())
}

#[tokio::test]
async fn malformed_and_unknown_ids_have_distinct_errors() {
    let mut lifecycle = Lifecycle::new();
    let jobs = Dispatcher::new("reports");
    let router = Http::new(routes(jobs)).into_router(lifecycle.handle());
    lifecycle.mark_ready();

    let malformed = request(&router, Method::GET, "/jobs/oops").await;
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
    let path = format!("/jobs/{}", CommandId::nil());
    let unknown = request(&router, Method::GET, &path).await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    assert_problem(&unknown, JobError::NOT_FOUND);
}
