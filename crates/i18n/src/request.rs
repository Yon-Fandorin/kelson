//! The language of one request, which the application can change before anything reads it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::{Language, Languages};

/// The language of one request, which can still change.
///
/// `kelson-http` makes one for each request of an `Http` that has languages, from its
/// `Accept-Language` header. A middleware can choose another with [`Self::set`], such as the one
/// that a user saved, and handlers then get it from [`Self::get`] or as a [`Language`]. Errors are
/// translated into the language that it holds when they are rendered. Clones share it, so a change
/// shows in every one of them; give a spawned task the [`Language`] itself.
///
/// With the `axum` feature it is an extractor of the requests that have one, as [`Language`] is.
#[derive(Clone, Debug)]
pub struct RequestLanguage(Arc<Request>);

#[derive(Debug)]
struct Request {
    // The languages that `RequestLanguage::set` chooses from.
    languages: Languages,
    state: Mutex<State>,
}

#[derive(Debug)]
struct State {
    language: Language,

    // The language that `RequestLanguage::get` returned last.
    read: Option<Language>,
}

impl RequestLanguage {
    /// Returns the language of the request.
    ///
    /// `kelson-http` then adds `Vary: Accept-Language` to the response, and `Content-Language` with
    /// the language read last, unless the application set one or the response is a 304. An error
    /// response names the language of its own message instead.
    ///
    /// Read it before the response is returned. A first read after that, as in a streaming body,
    /// adds neither header, so a shared cache can give the body to a request for another language.
    /// Read the [`Language`] in the handler and move it into the stream.
    #[must_use]
    pub fn get(&self) -> Language {
        let mut state = self.state();
        let language = state.language;
        state.read = Some(language);

        language
    }

    /// Changes the language of the request to the one that [`Languages::find`] gives for `tag`, and
    /// returns whether there is one. Without one, nothing changes.
    ///
    /// Call it before anything reads the language, such as in a middleware ahead of the handlers:
    /// what was read earlier stays in the earlier language. When a cookie or a login decided the
    /// language, also add `Vary: Cookie` or `Cache-Control: private` to the response, because a
    /// cache only learns that it depends on `Accept-Language`.
    pub fn set(&self, tag: &str) -> bool {
        let Some(language) = self.0.languages.find(tag) else {
            return false;
        };

        self.state().language = language;

        true
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Nothing panics while the lock is held, and either value would still be a whole one.
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

// Starts a request with `language` chosen from `languages`.
#[doc(hidden)]
pub fn request_language(languages: Languages, language: Language) -> RequestLanguage {
    let state = Mutex::new(State {
        language,
        read: None,
    });

    RequestLanguage(Arc::new(Request { languages, state }))
}

// Returns the language that `requested` holds, without counting as a read.
#[doc(hidden)]
pub fn current_language(requested: &RequestLanguage) -> Language {
    requested.state().language
}

// Returns the language that `RequestLanguage::get` returned last, if it was called.
#[doc(hidden)]
pub fn read_language(requested: &RequestLanguage) -> Option<Language> {
    requested.state().read
}
