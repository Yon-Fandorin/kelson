use std::time::Duration;

use axum::{
    Router,
    extract::Request,
    middleware::{Next, from_fn},
    routing::get,
};
use kelson_error::{builtin, testkit::assert_problem};
use kelson_http::{Http, RequestContext, RequestTimeout, lifecycle::Lifecycle};
use tokio::time;

use super::support::fetch;

#[tokio::test(start_paused = true)]
async fn a_context_extracted_before_the_route_sees_its_new_deadline() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let outer = from_fn(
        |ctx: RequestContext, request: Request, next: Next| async move {
            assert_eq!(ctx.remaining(), Some(Duration::from_secs(30)));
            time::advance(Duration::from_secs(2)).await;
            let response = next.run(request).await;
            assert_eq!(ctx.remaining(), Some(Duration::from_secs(3)));

            response
        },
    );

    let route = get(|ctx: RequestContext| async move {
        assert_eq!(ctx.remaining(), Some(Duration::from_secs(3)));
    })
    .layer(RequestTimeout::new(Duration::from_secs(5)))
    .layer(outer);

    let router = Http::new(Router::new().route("/", route)).into_router(lifecycle.handle());

    assert_eq!(fetch(&router, "/").await.status(), 200);
}

#[tokio::test]
async fn extracting_the_context_without_http_returns_an_internal_error() {
    let routes = Router::new().route("/", get(|_: RequestContext| async {}));
    let response = fetch(&routes, "/").await;
    assert_eq!(response.status(), 500);
    assert_problem(&response, builtin::INTERNAL);
}
