use axum::{
    Router,
    body::Body,
    http::{HeaderMap, Request},
    routing::get,
};
use kelson_http::{Http, lifecycle::Lifecycle};

use super::support::{call, fetch};

#[tokio::test]
async fn ids_reach_handlers_and_responses() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(echo_ids()).into_router(lifecycle.handle());

    let first = fetch(&router, "/").await;
    let second = fetch(&router, "/").await;
    for response in [&first, &second] {
        let id = response.headers()["x-request-id"].to_str().unwrap();
        assert_generated(id);
        assert_eq!(response.body(), id.as_bytes());
    }

    assert_ne!(
        first.headers()["x-request-id"],
        second.headers()["x-request-id"]
    );
}

#[tokio::test]
async fn request_ids_outside_the_accepted_form_are_replaced() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let router = Http::new(echo_ids()).into_router(lifecycle.handle());
    let longest = "a".repeat(128);
    let too_long = "a".repeat(129);

    for (sent, accepted) in [
        (&["test.1"][..], true),
        (&["A-z_0.9"], true),
        (&[longest.as_str()], true),
        (&[too_long.as_str()], false),
        (&[""], false),
        (&["a/b"], false),
        (&["a=b"], false),
        (&["a b"], false),
        (&["one", "two"], false),
    ] {
        let mut request = Request::get("/");
        for id in sent {
            request = request.header("x-request-id", *id);
        }

        let response = call(&router, request.body(Body::empty()).unwrap()).await;
        let ids: Vec<_> = response.headers().get_all("x-request-id").iter().collect();
        assert_eq!(ids.len(), 1, "{sent:?}");
        let id = ids[0].to_str().unwrap();
        if accepted {
            assert_eq!(id, sent[0]);
        } else {
            assert_generated(id);
        }

        assert_eq!(response.body(), id.as_bytes(), "handler IDs for {sent:?}");
    }
}

#[tokio::test]
async fn an_id_set_by_the_handler_gives_way_to_the_request_id() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let routes = Router::new().route(
        "/",
        get(|| async { ([("x-request-id", "upstream")], "ok") }),
    );
    let router = Http::new(routes).into_router(lifecycle.handle());
    let request = Request::get("/")
        .header("x-request-id", "known-id")
        .body(Body::empty())
        .unwrap();

    let response = call(&router, request).await;
    let ids: Vec<_> = response.headers().get_all("x-request-id").iter().collect();
    assert_eq!(ids, ["known-id"]);
}

// Answers with every request ID that the handler sees, joined with `|`.
fn echo_ids() -> Router {
    Router::new().route(
        "/",
        get(|headers: HeaderMap| async move {
            headers
                .get_all("x-request-id")
                .iter()
                .map(|value| value.to_str().unwrap())
                .collect::<Vec<_>>()
                .join("|")
        }),
    )
}

fn assert_generated(id: &str) {
    assert_eq!(id.len(), 32, "{id:?}");
    assert!(id.bytes().all(|b| b.is_ascii_hexdigit()), "{id:?}");
}
