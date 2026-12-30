use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, header},
    routing::get,
};
use kelson_http::{
    Http,
    i18n::{Language, RequestLanguage},
    lifecycle::Lifecycle,
};
use tower::ServiceExt;
use tracing::{Level, subscriber::set_default};
use tracing_subscriber::{
    Layer, Registry,
    layer::{Context, SubscriberExt},
};

use super::support::Fields;

#[tokio::test]
async fn a_language_without_languages_is_refused_in_english_and_logged() {
    let mut lifecycle = Lifecycle::new();
    lifecycle.mark_ready();
    let language = get(|language: Language| async move { language.to_string() });
    let routes = Router::new()
        .route("/language", language)
        .route("/handle", get(|_: RequestLanguage| async { "ok" }));
    let router = Http::new(routes).into_router(lifecycle.handle());

    let logs = LanguageLogs::default();
    let _guard = set_default(Registry::default().with(logs.clone()));
    for path in ["/language", "/handle"] {
        let request = Request::get(path)
            .header(header::ACCEPT_LANGUAGE, "ko")
            .body(Body::empty())
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();

        assert_eq!(response.status(), 500, "{path}");
        assert_eq!(response.headers()[header::CONTENT_LANGUAGE], "en", "{path}");
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        assert_eq!(
            body, r#"{"code":"kelson.internal","detail":"An internal error occurred."}"#,
            "{path}"
        );
    }

    let fix = "a handler asked for the request language, but Http has no languages or this ran \
               outside the router of Http; call Http::texts or Http::languages";
    let logged = (Level::ERROR, fix.to_owned());
    assert_eq!(*logs.0.lock().unwrap(), [logged.clone(), logged]);
}

// Keeps the messages that the language extractors log.
#[derive(Clone, Default)]
struct LanguageLogs(Arc<Mutex<Vec<(Level, String)>>>);

impl Layer<Registry> for LanguageLogs {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, Registry>) {
        if event.metadata().target() == "kelson_i18n" {
            let mut fields = BTreeMap::new();
            event.record(&mut Fields(&mut fields));
            let level = *event.metadata().level();
            let message = fields.remove("message");
            self.0
                .lock()
                .unwrap()
                .extend(message.map(|message| (level, message)));
        }
    }
}
