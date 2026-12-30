use std::{
    convert::Infallible, fmt, io, mem, net::SocketAddr, num::NonZeroUsize, sync::Arc,
    time::Duration,
};

use axum::{
    Router, extract::Request, middleware::from_fn_with_state, response::IntoResponse,
    routing::Route, serve::Listener,
};
use kelson_auth::{LocalGate, Origin};
use kelson_error::Renderer;
use kelson_i18n::Languages;
#[cfg(feature = "i18n")]
use kelson_i18n::Texts;
use kelson_lifecycle::Handle;
use tokio::net::{TcpListener, TcpStream};
use tower::{Layer, Service};

#[cfg(feature = "compression")]
use super::compression::compress;
#[cfg(feature = "i18n")]
use super::translations::ModuleTexts;
use super::{
    Rendering,
    health::{Health, ReadyCheck},
    middleware, serve,
};

/// HTTP settings for an axum router.
#[derive(Debug)]
#[must_use]
pub struct Http {
    routes: Router,
    layers: Vec<OuterLayer>,
    limits: serve::Limits,
    local_only: bool,
    proxied: Vec<Origin>,
    compression: bool,
    health: Health,
    languages: Option<Languages>,
    renderer: Option<Arc<Renderer>>,

    // The `texts` that translate errors, the first of which also lists the languages.
    #[cfg(feature = "i18n")]
    texts: Vec<&'static dyn ModuleTexts>,
}

// Each layer needs the finished router only once, before serving any requests.
struct OuterLayer(Box<dyn FnOnce(Router) -> Router + Send + Sync>);

impl fmt::Debug for OuterLayer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OuterLayer").finish_non_exhaustive()
    }
}

impl Http {
    /// Creates a builder for `routes`. [`Self::into_router`] applies the request defaults.
    pub fn new(routes: Router) -> Self {
        Self {
            routes,
            layers: Vec::new(),
            limits: serve::Limits::default(),
            local_only: false,
            proxied: Vec::new(),
            compression: true,
            health: Health::Enabled(None),
            languages: None,
            renderer: None,
            #[cfg(feature = "i18n")]
            texts: Vec::new(),
        }
    }

    /// Wraps the whole service, including probes and fallbacks. As with
    /// [`Router::layer`], the last layer added sees the request first.
    ///
    /// Use this to answer before [`Self::local_only`] or admission, even after
    /// admission closes. If the layer answers directly, `Http` skips request IDs,
    /// logging, error rendering, language selection, compression and draining the
    /// request body, so a client that is still sending can see its connection fail.
    /// Nothing here limits how long the layer takes or catches its panics. Put
    /// middleware that needs those services on the routes you pass to [`Self::new`].
    ///
    /// The layer runs after axum has chosen a route and wraps each route on its
    /// own, so it cannot rewrite the path. To limit all requests together, use a
    /// layer that shares its state, such as tower's `GlobalConcurrencyLimitLayer`.
    /// It sees response bodies after compression.
    ///
    /// [`Self::serve`] and [`Self::serve_with_listener`] supply
    /// [`ConnectInfo<SocketAddr>`](axum::extract::ConnectInfo) and, with
    /// [`Self::local_only`], [`LocalGate`] before this layer runs.
    ///
    /// This example needs `tower-http` 0.7 with the `cors` feature.
    ///
    /// ```
    /// use kelson_http::{Http, axum::{Router, http::HeaderValue}};
    /// use tower_http::cors::CorsLayer;
    ///
    /// let origin = HeaderValue::from_static("https://app.example.org");
    /// let cors = CorsLayer::new().allow_origin(origin);
    /// let http = Http::new(Router::new()).layer(cors);
    /// ```
    pub fn layer<L>(mut self, layer: L) -> Self
    where
        L: Layer<Route> + Clone + Send + Sync + 'static,
        L::Service: Service<Request> + Clone + Send + Sync + 'static,
        <L::Service as Service<Request>>::Response: IntoResponse + 'static,
        <L::Service as Service<Request>>::Error: Into<Infallible> + 'static,
        <L::Service as Service<Request>>::Future: Send + 'static,
    {
        self.layers
            .push(OuterLayer(Box::new(move |router| router.layer(layer))));

        self
    }

    /// Sets how long [`Self::serve`] and [`Self::serve_with_listener`] wait for
    /// a complete set of HTTP/1 request headers. The default is 30 seconds.
    /// The wait includes idle time before the first request and between
    /// requests on a keep-alive connection. On timeout the server closes
    /// the connection without sending a response.
    ///
    /// Pass `None` to disable the timeout. A timeout too long to represent
    /// never expires. With zero, the server can still read headers that
    /// are already available.
    ///
    /// This limit ends when the headers arrive. It does not cover request
    /// bodies, handlers, streaming responses or WebSockets. HTTP/2 connections
    /// have no such timeout. An idle one can delay shutdown indefinitely
    /// unless you limit the total wait.
    /// [`RequestTimeout`](crate::RequestTimeout) sets a separate limit from
    /// admission through response creation.
    pub fn header_read_timeout(mut self, timeout: impl Into<Option<Duration>>) -> Self {
        self.limits.header_read_timeout = timeout.into();

        self
    }

    /// Limits concurrent HTTP connections on this listener. By default
    /// [`Self::serve`] and [`Self::serve_with_listener`] accept any number.
    /// Values above [`tokio::sync::Semaphore::MAX_PERMITS`] use that maximum.
    ///
    /// At capacity the server waits for a slot before accepting another
    /// connection. Waiting helps avoid losing requests during short bursts.
    /// A connection in the operating system's queue can already look connected
    /// to the client. [`Self::close_when_full`] changes how the server handles
    /// new connections at capacity.
    ///
    /// Unlike a request limit set with [`Handle::limited`], this limit counts
    /// connections even before the client sends any headers. A silent client
    /// can hold a slot indefinitely if you disable [`Self::header_read_timeout`].
    /// Even with that timeout, a client that does not read its response or an
    /// idle HTTP/2 connection can hold one. Health probes on this listener need
    /// a slot too.
    ///
    /// A WebSocket upgrade frees the HTTP slot. To limit WebSockets, share
    /// one limit from [`Handle::limited`] across handlers. Call `try_admit`
    /// before upgrading and hold the permit in the callback until it returns.
    pub fn max_connections(mut self, max: NonZeroUsize) -> Self {
        self.limits.max_connections = Some(max);

        self
    }

    /// Accepts and immediately closes new connections without a response
    /// when the listener reaches [`Self::max_connections`]. This lets a load
    /// balancer or client try another server right away.
    ///
    /// This has no effect unless you set [`Self::max_connections`].
    pub fn close_when_full(mut self) -> Self {
        self.limits.close_when_full = true;

        self
    }

    /// Requires a loopback TCP peer, and a Host and any Origin that name the
    /// listener as `127.0.0.1`, `[::1]`, `localhost` or its own IP address, on
    /// each request that reaches this check. [`LocalGate::check`] gives the
    /// exact rule, such as when Origin may be left out. Each accepted request
    /// carries a [`Destination`](crate::Destination) extension that says which
    /// address it named.
    ///
    /// A refused request gets 403, health probes included. The reason is
    /// logged at the `debug` level. Disabled by default.
    ///
    /// A request target with an authority gets 403 too, and a request over
    /// HTTP/2 usually has one, so keep a proxy's connection to this service on
    /// HTTP/1.1.
    ///
    /// Use [`Self::serve`] or [`Self::serve_with_listener`]. For manual setup, see
    /// [`Self::into_router`].
    ///
    /// This check is no login. Local processes can send any headers, so
    /// authenticate users separately, and do not change state when answering a
    /// `GET`.
    pub fn local_only(mut self) -> Self {
        self.local_only = true;

        self
    }

    /// Enables [`Self::local_only`] and also accepts requests that a reverse
    /// proxy on this computer forwards for these origins. A later call adds to
    /// them.
    ///
    /// Only the gates that [`Self::serve`] and [`Self::serve_with_listener`] build use
    /// this list. With [`Self::into_router`], pass the origins directly to
    /// [`LocalGate::proxied_origins`] on the gate you supply.
    ///
    /// The proxy has to pass on the Host that the browser sent, as
    /// `proxy_set_header Host $host;` does in nginx.
    /// [`LocalGate::proxied_origins`] tells what happens with a proxy that
    /// replaces it. A handler learns which address a request named from its
    /// [`Destination`](crate::Destination) extension.
    ///
    /// ```
    /// use kelson_http::{
    ///     Destination, Http, Origin,
    ///     axum::{Extension, Router, routing::get},
    /// };
    ///
    /// async fn address(Extension(destination): Extension<Destination>) -> String {
    ///     format!("This page is at {}/address", destination.origin())
    /// }
    ///
    /// let app: Origin = "https://app.example.org".parse()?;
    /// let routes = Router::new().route("/address", get(address));
    /// let http = Http::new(routes).proxied_origins([app]);
    /// # Ok::<(), kelson_http::InvalidOrigin>(())
    /// ```
    pub fn proxied_origins(mut self, origins: impl IntoIterator<Item = Origin>) -> Self {
        self.proxied.extend(origins);

        self.local_only()
    }

    /// Omits the gzip layer, so it cannot change the status to 406, add
    /// `Accept-Encoding` to `Vary` or remove the application's `Content-Length`.
    ///
    /// This works even if another dependency enables the default `compression`
    /// feature. Without that feature, the service already omits the layer.
    pub fn without_compression(mut self) -> Self {
        self.compression = false;

        self
    }

    /// Leaves all methods on `/health/live`, `/health/ready` and `/health/startup`
    /// to the application's routes and fallback. The usual local access and
    /// admission checks still apply. A check registered with [`Self::ready_when`]
    /// before or after this call never runs.
    ///
    /// If you answer a readiness probe yourself, return 200 only while
    /// [`Handle::phase`] is `Phase::Ready`, so that a load balancer moves traffic
    /// away during the shutdown delay.
    pub fn without_health(mut self) -> Self {
        self.health = Health::Disabled;

        self
    }

    /// Adds a readiness check of the application. While the lifecycle is
    /// ready, the probe calls `check` for each `GET` or `HEAD` request to
    /// `/health/ready` that passes any enabled [`Self::local_only`] checks.
    /// A request rejected by `local_only` gets 403 without calling `check`.
    ///
    /// For these probe requests, `true` means success. The check must only
    /// read state and return immediately. It does not run for other paths,
    /// methods or lifecycle phases.
    ///
    /// The check changes only the probe's answer. Other requests are
    /// admitted as before, so a load balancer that reads the probe
    /// decides what a 503 means for traffic. A later call replaces an
    /// earlier check. [`Self::without_health`] disables the probe and its check.
    pub fn ready_when(mut self, check: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        if let Health::Enabled(ready) = &mut self.health {
            *ready = Some(ReadyCheck::new(check));
        }

        self
    }

    /// Sets the languages that requests choose from, the first one the default. Each request gets
    /// the one that its `Accept-Language` headers ask for, by [`Languages::for_headers`].
    /// Handlers can take it as a [`Language`](kelson_i18n::Language) argument or change it through
    /// [`RequestLanguage`](kelson_i18n::RequestLanguage). A later call replaces the list.
    ///
    /// Reading the language adds `Vary: Accept-Language` to the response. For a rendered error,
    /// `Content-Language` names the language of the detail, including any fallback. The renderer
    /// omits the header if it cannot identify that language. For other responses, `Http` sets
    /// `Content-Language` to the last language read unless the application set the header or
    /// the status is 304.
    ///
    /// Without this call or `Http::texts`, built-in errors use English and a handler that
    /// takes the language answers with 500.
    ///
    /// Built-in errors have English and Korean messages. `Http::texts`, with the `i18n`
    /// feature, translates yours from `texts!` and takes its languages from there, so this is for
    /// another list or for translations of another kind, which go to [`Self::renderer`].
    ///
    /// With another list, such as `en` and `ko` beside texts in `en` and `ko-KR`, a request for
    /// Korean gets `ko`, for which those files have no errors, so yours are English.
    ///
    /// If a handler reads `fr` but returns English text from a library that only has `en`,
    /// set `Content-Language` to `en` yourself.
    ///
    /// ```
    /// use kelson_http::{Http, i18n::Languages};
    /// # use kelson_http::axum::Router;
    ///
    /// let http = Http::new(Router::new()).languages(Languages::new(["en", "ko"])?);
    /// # Ok::<(), kelson_http::i18n::InvalidLanguage>(())
    /// ```
    pub fn languages(mut self, languages: Languages) -> Self {
        self.languages = Some(languages);

        self
    }

    /// Translates errors with the `errors.ftl` of `texts`, the `all()` of a `texts!` module, and
    /// gives requests its languages unless [`Self::languages`] sets others. Handlers then take the
    /// language of their request as a [`Language`](kelson_i18n::Language) argument and render
    /// texts with it.
    ///
    /// A later call adds its error translations, looked for after those of earlier calls; the
    /// languages stay those of the first. The translations of a
    /// [catalog](crate::error::Renderer::with_catalog) of [`Self::renderer`] come before all of
    /// them.
    ///
    /// ```
    /// use kelson_http::{Http, axum::{Router, routing::get}, i18n::Language};
    ///
    /// mod text {
    ///     kelson_http::i18n::texts!("tests/locales", ["en", "ko"]);
    /// }
    ///
    /// async fn tag(language: Language) -> String {
    ///     language.to_string()
    /// }
    ///
    /// let http = Http::new(Router::new().route("/language", get(tag))).texts(text::all());
    /// ```
    #[cfg(feature = "i18n")]
    pub fn texts<T: 'static>(mut self, texts: &'static Texts<T>) -> Self {
        self.texts.push(texts);

        self
    }

    /// Renders error responses with `renderer`, such as to turn on response fields or to change
    /// the body, in place of the renderer that
    /// [`init_http_renderer`](crate::error::init_http_renderer) set. A later call replaces it.
    ///
    /// ```
    /// use kelson_http::{Http, error::{Renderer, ResponseField}};
    /// # use kelson_http::axum::Router;
    ///
    /// let renderer = Renderer::new().include([ResponseField::TraceId]);
    /// let http = Http::new(Router::new()).renderer(renderer);
    /// ```
    pub fn renderer(mut self, renderer: Renderer) -> Self {
        self.renderer = Some(Arc::new(renderer));

        self
    }

    /// Binds a TCP listener, serves HTTP/1 without TLS and starts graceful
    /// shutdown when admission closes. The server also accepts cleartext
    /// HTTP/2 if any dependency enables `hyper-util/http2`, including through
    /// `axum/http2`. It does not enable extended CONNECT for HTTP/2 WebSockets.
    ///
    /// By default, clients have 30 seconds to send HTTP/1 request headers,
    /// including idle time between requests. See [`Self::header_read_timeout`].
    /// Use [`Self::max_connections`] to limit concurrent connections.
    ///
    /// After binding, delegates to [`Self::serve_with_listener`], which supplies the
    /// peer's `ConnectInfo<SocketAddr>` and tries to set `TCP_NODELAY`.
    ///
    /// # Errors
    ///
    /// Returns errors setting up the listener or the local access check.
    /// The server continues after individual connection errors.
    /// [`Self::local_only`] rejects non-loopback addresses before binding.
    ///
    /// # Panics
    ///
    /// Requires a Tokio runtime with I/O and time enabled.
    pub async fn serve(self, address: SocketAddr, lifecycle: Handle) -> io::Result<()> {
        if self.local_only && !address.ip().is_loopback() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "local HTTP requires a loopback address",
            ));
        }

        let listener = TcpListener::bind(address).await.map_err(|error| {
            io::Error::new(error.kind(), format!("cannot listen on {address}: {error}"))
        })?;

        self.serve_with_listener(listener, lifecycle).await
    }

    /// Serves HTTP on a bound TCP listener until admission closes, then drains
    /// connections. If an HTTP/1 client stops partway through the headers,
    /// shutdown waits at most the time left on the [header timeout](Self::header_read_timeout)
    /// (30 seconds by default). With the timeout disabled, the wait can be
    /// indefinite. Streaming responses and idle HTTP/2 connections can also
    /// delay shutdown indefinitely. Limit the total wait separately.
    ///
    /// Dropping this future stops the listener. Open connections keep serving
    /// until admission closes, then start graceful shutdown on their own.
    ///
    /// Each request carries the peer's [`ConnectInfo<SocketAddr>`](axum::extract::ConnectInfo),
    /// even without [`Self::local_only`]. A listener that wraps a [`TcpListener`]
    /// must report the actual bound address from [`Listener::local_addr`] and
    /// the peer address from [`Listener::accept`].
    ///
    /// The server tries to set `TCP_NODELAY` on each connection so small writes,
    /// such as WebSocket messages, need not wait for the client to acknowledge
    /// the previous write.
    ///
    /// # Errors
    ///
    /// Returns an error if the listener's address cannot be read. With
    /// [`Self::local_only`], the address must be loopback with a nonzero port.
    ///
    /// # Panics
    ///
    /// Requires a Tokio runtime with I/O and time enabled.
    pub async fn serve_with_listener(
        mut self,
        listener: impl Listener<Io = TcpStream, Addr = SocketAddr>,
        lifecycle: Handle,
    ) -> io::Result<()> {
        let bound_address = listener.local_addr()?;
        let limits = self.limits;
        let local_only = self.local_only;
        let proxied = mem::take(&mut self.proxied);
        let mut router = self.into_router(lifecycle.clone());
        if local_only {
            let gate = LocalGate::new(bound_address)?.proxied_origins(proxied);
            router = router.layer(axum::Extension(gate));
        }

        tracing::info!(target: "kelson_http::http", address = %bound_address, "HTTP listening");
        serve::run(listener, router, lifecycle, limits).await;

        Ok(())
    }

    /// Wraps all current routes and fallbacks. Unless [`Self::without_health`]
    /// was called, reserves `/health/live`, `/health/ready` and `/health/startup` for probes.
    /// [`Self::ready_when`] adds a check to `/health/ready`. Add application
    /// routes before wrapping them. Use [`Self::layer`] for CORS.
    ///
    /// The admission check returns 503 with `Retry-After: 1` when it refuses
    /// a request. The error code is `kelson.unavailable` during startup and
    /// `kelson.draining` once shutdown closes admission.
    ///
    /// Let each request pass through one `Http` only. For shared settings,
    /// [merge](Router::merge) the routes first and combine all checks in one
    /// [`Self::ready_when`]. If you merge two wrapped routers, only the one
    /// whose fallback axum keeps answers the probes, unless a route such as
    /// `/{*path}` matches them first. With two defaults, `a.merge(b)` uses `b`'s
    /// fallback. Only one router may have a custom fallback.
    ///
    /// With [`Self::local_only`], add `axum::Extension` containing a
    /// [`LocalGate`] built from your bound listener as an outer layer on the
    /// returned router, then call
    /// `into_make_service_with_connect_info::<SocketAddr>()` on the router.
    /// Adding the extension to application routes before wrapping them leaves it
    /// invisible to the local access check. Missing either value returns 403. An outer
    /// `CorsLayer` answers OPTIONS before the router checks local access.
    ///
    /// The gate that you add decides which addresses pass, so give it the
    /// proxied origins with [`LocalGate::proxied_origins`]. Those of
    /// [`Self::proxied_origins`] reach only the gates that [`Self::serve`] and
    /// [`Self::serve_with_listener`] build.
    ///
    /// The router sees requests only after their headers arrive. Serving it
    /// with [`axum::serve()`] skips [`Self::header_read_timeout`],
    /// [`Self::max_connections`] and [`Self::close_when_full`].
    ///
    /// [`Self::serve`] and [`Self::serve_with_listener`] try to set `TCP_NODELAY`. When
    /// serving this router yourself, set it on each connection with axum's
    /// [`ListenerExt::tap_io`](axum::serve::ListenerExt::tap_io), or a small write can wait
    /// tens of milliseconds until the client acknowledges the one before it.
    ///
    /// Leaves each request body to your code. Extractors read it up to axum's
    /// [`DefaultBodyLimit`](axum::extract::DefaultBodyLimit), and a handler
    /// that does not read it can run before it arrives. A handler that reads
    /// [`Request`](axum::extract::Request) or [`Body`](axum::body::Body) must
    /// limit it itself.
    ///
    /// Chunks below 4 KiB are joined. After the first thousand or so, each
    /// may be held back for a millisecond or two (about 15 ms on Windows,
    /// whose timers are coarser) to join what follows, which slows a handler
    /// that replies to small messages one at a time.
    ///
    /// Before it returns the response to an admitted HTTP/1 request, the
    /// service reads and drops what your code left of the body. It does so for
    /// the 500 of a panic, the 504 of the timeout and the 503 of the shutdown
    /// deadline too. It reads up to 2 MiB for at most 5 seconds, and after the
    /// timeout or the shutdown deadline only what has arrived. The response
    /// carries `Connection: close` if the end of the body is not reached, if
    /// the body has failed, or if the client still waits for `100 Continue`.
    ///
    /// The 30 second timeout, which
    /// [`RequestTimeout`](crate::RequestTimeout) changes, and the admission
    /// permit cover the request through response creation, excluding response
    /// streaming. Poll on a Tokio runtime with time enabled.
    ///
    /// The router replaces the body of a response that was not rendered from an
    /// [`error::Error`](struct@crate::error::Error) with a safe error body in two cases: any 500,
    /// and a 400, 404, 405, 413, 415 or 422 whose `Content-Type` is missing or
    /// `text/plain`. The second case covers axum's route misses and its
    /// rejections with those statuses. With another media type, such as JSON or
    /// HTML, those six statuses keep your body and headers, so leave request
    /// input out of them. A repeated `Content-Type`, or one that does not start with
    /// a valid media type, counts as missing. Replacing a body removes its validators.
    ///
    /// The default gzip layer accepts `Accept-Encoding: *`. It skips compression for
    /// responses with `ETag`, `Content-Digest`, `Repr-Digest`, `Digest` or `Content-MD5`.
    /// If the client rules out both gzip and identity, the layer changes the status
    /// to 406 after the handler returns, even for a body it would skip. The handler's
    /// changes still take effect. [`Self::without_compression`] disables this negotiation.
    ///
    /// The number of distinct response header names is limited, counted as the
    /// routes return them: 6,545 for a response whose body is replaced this
    /// way, 6,547 for one rendered from an [`error::Error`](struct@crate::error::Error) or to a
    /// request whose language was read, and 6,549 for any other. A response
    /// over its limit is replaced with the default renderer's 500.
    pub fn into_router(self, lifecycle: Handle) -> Router {
        let rendering = Rendering::new(
            self.languages,
            self.renderer,
            #[cfg(feature = "i18n")]
            self.texts,
        );

        let mut router = self.routes.layer(from_fn_with_state(
            (lifecycle, self.local_only, self.health, rendering),
            middleware::handle,
        ));

        #[cfg(feature = "compression")]
        if self.compression {
            router = compress(router);
        }

        for OuterLayer(apply) in self.layers {
            router = apply(router);
        }

        router
    }
}

impl From<Router> for Http {
    fn from(routes: Router) -> Self {
        Self::new(routes)
    }
}
