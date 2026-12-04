//! The client: the active route, a small keep-alive pool and HTTP requests.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use arc_swap::ArcSwap;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::client::conn::http1;
use hyper::header::{self, HeaderMap};
use hyper_util::rt::TokioIo;
use parking_lot::{Mutex, RwLock};
use streamchat_core::net::{BoxFuture, Http, Method, NetError, Request, Response, USER_AGENT};
use tokio::sync::watch;
use tokio::time::{Instant, timeout};
use url::Url;

use crate::connect::Dialer;
use crate::decode::decode_body;
use crate::route::{Path, Route};
use crate::tls;

/// Called after every finished request with its URL and how long it took (and the error when it
/// failed). This is what feeds the route supervisor's view of how throttled services behave.
pub type Observer = Arc<dyn Fn(&str, Result<Duration, (&NetError, Duration)>) + Send + Sync>;

/// What `Accept-Encoding` offers unless a request sets its own.
const ACCEPT_ENCODING: &str = "gzip, deflate, br";
/// How long a pooled connection may wait for the dispatcher to become ready again.
const RETURN_WAIT: Duration = Duration::from_secs(5);

/// Settings of a [`NetClient`].
#[derive(Clone, Debug)]
pub struct NetOptions {
    /// The route to start with.
    pub route: Route,
    /// Time allowed for DNS and TCP connect, to the server or to the proxy.
    pub connect_timeout: Duration,
    /// Time allowed for a proxy to open its tunnel, TCP connect included.
    pub proxy_timeout: Duration,
    /// How long an idle keep-alive connection is kept for reuse.
    pub idle_timeout: Duration,
    /// Idle connections kept per host and path (`0` turns reuse off).
    pub max_idle_per_host: usize,
    /// Fixed addresses for host names, used instead of DNS (tests, diagnostics). The port of the
    /// address replaces the port of the URL.
    pub resolve: Vec<(String, SocketAddr)>,
}

impl Default for NetOptions {
    fn default() -> NetOptions {
        NetOptions {
            route: Route::Direct,
            connect_timeout: Duration::from_secs(10),
            proxy_timeout: Duration::from_secs(15),
            idle_timeout: Duration::from_secs(30),
            max_idle_per_host: 2,
            resolve: Vec::new(),
        }
    }
}

/// HTTPS and WebSocket client with a runtime-switchable route. Cheap to clone; clones share
/// the route, the pool and the observer.
///
/// Environment proxy variables (`HTTP_PROXY`, `HTTPS_PROXY`) and the system proxy are ignored:
/// the route is the only way a connection can be diverted.
#[derive(Clone)]
pub struct NetClient {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub(crate) dialer: Dialer,
    route: ArcSwap<Route>,
    /// Bumped on every route change, to wake requests and sockets that may need to end.
    route_epoch: watch::Sender<u64>,
    pool: Mutex<HashMap<PoolKey, Vec<Idle>>>,
    observer: RwLock<Option<Observer>>,
    idle_timeout: Duration,
    max_idle: usize,
}

/// Connections are reusable only between requests with the same key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PoolKey {
    tls: bool,
    host: String,
    port: u16,
    path: Path,
}

struct Conn {
    sender: http1::SendRequest<Full<Bytes>>,
    read: Arc<AtomicU64>,
}

struct Idle {
    conn: Conn,
    since: Instant,
}

/// Where a URL points.
pub(crate) struct Target {
    pub(crate) tls: bool,
    /// Host name or address, IPv6 without brackets: what TCP, SNI and the route need.
    pub(crate) host: String,
    pub(crate) port: u16,
    /// The `Host` header value.
    pub(crate) authority: String,
    pub(crate) path_and_query: String,
}

impl Target {
    pub(crate) fn parse(url: &Url, websocket: bool) -> Result<Target, NetError> {
        let tls = match (url.scheme(), websocket) {
            ("https", false) | ("wss", true) => true,
            ("http", false) | ("ws", true) => false,
            (scheme, _) => return Err(NetError::BadUrl(format!("unsupported scheme {scheme}:"))),
        };
        let host = match url.host() {
            Some(url::Host::Domain(d)) => d.to_string(),
            Some(url::Host::Ipv4(a)) => a.to_string(),
            Some(url::Host::Ipv6(a)) => a.to_string(),
            None => return Err(NetError::BadUrl("no host".into())),
        };
        let port = url.port_or_known_default().ok_or_else(|| NetError::BadUrl("no port".into()))?;
        let host_str = url.host_str().unwrap_or_default();
        let authority = match url.port() {
            Some(p) => format!("{host_str}:{p}"),
            None => host_str.to_string(),
        };
        let path_and_query = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_string(),
        };
        Ok(Target { tls, host, port, authority, path_and_query })
    }
}

pub(crate) fn parse_url(text: &str) -> Result<Url, NetError> {
    Url::parse(text).map_err(|e| NetError::BadUrl(format!("{e}")))
}

/// Whether any response bytes arrived for a request, across redirects and connections.
#[derive(Default)]
pub(crate) struct Progress {
    earlier: AtomicBool,
    current: Mutex<Option<(Arc<AtomicU64>, u64)>>,
}

impl Progress {
    pub(crate) fn watch(&self, counter: &Arc<AtomicU64>) {
        *self.current.lock() = Some((counter.clone(), counter.load(Ordering::Relaxed)));
    }

    fn hop_done(&self) {
        self.earlier.store(true, Ordering::Relaxed);
    }

    pub(crate) fn received(&self) -> bool {
        self.earlier.load(Ordering::Relaxed)
            || self.current.lock().as_ref().is_some_and(|(c, start)| c.load(Ordering::Relaxed) > *start)
    }
}

/// The outcome of one request/response exchange within a redirect chain.
enum Hop {
    Redirect { to: Url, status: u16 },
    Done(Response),
}

impl NetClient {
    pub fn new(options: NetOptions) -> NetClient {
        let dialer = Dialer {
            resolve: options.resolve,
            connect_timeout: options.connect_timeout,
            proxy_timeout: options.proxy_timeout,
            tls: tls::system(),
        };
        NetClient {
            inner: Arc::new(Inner {
                dialer,
                route: ArcSwap::from_pointee(options.route),
                route_epoch: watch::Sender::new(0),
                pool: Mutex::new(HashMap::new()),
                observer: RwLock::new(None),
                idle_timeout: options.idle_timeout,
                max_idle: options.max_idle_per_host,
            }),
        }
    }

    /// The active route.
    pub fn route(&self) -> Route {
        Route::clone(&self.inner.route.load())
    }

    /// Switches the route. New connections follow it at once; idle connections, requests in
    /// flight and open WebSockets whose path changes are closed (requests fail with
    /// [`NetError::Connect`], sockets end with [`streamchat_core::net::WsEvent::Closed`]) so that
    /// their owners reconnect along the new path. Returns `false` when the route is unchanged.
    pub fn set_route(&self, route: Route) -> bool {
        if **self.inner.route.load() == route {
            return false;
        }
        log::info!(target: "net", "route: {}", route_for_log(&route));
        self.inner.route.store(Arc::new(route.clone()));
        self.inner.pool.lock().retain(|key, _| route.path_for(&key.host) == key.path);
        self.inner.route_epoch.send_modify(|n| *n = n.wrapping_add(1));
        true
    }

    /// Sets (or with `None` removes) the function told about every finished request.
    pub fn set_observer(&self, observer: Option<Observer>) {
        *self.inner.observer.write() = observer;
    }

    pub(crate) fn path_for(&self, host: &str) -> Path {
        self.inner.route.load().path_for(host)
    }

    /// Resolves once a route change alters the path of connections to `host`.
    pub(crate) async fn path_changed(&self, host: &str, path: &Path) {
        let mut epoch = self.inner.route_epoch.subscribe();
        loop {
            if self.path_for(host) != *path {
                return;
            }
            if epoch.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    async fn execute(&self, req: Request) -> Result<Response, NetError> {
        let started = Instant::now();
        let progress = Progress::default();
        let result = match timeout(req.timeout, self.follow(&req, &progress)).await {
            Ok(result) => result,
            Err(_) => Err(NetError::Timeout { received: progress.received() }),
        };
        let elapsed = started.elapsed();
        let observer = self.inner.observer.read().clone();
        if let Some(observer) = observer {
            let outcome = result.as_ref().map(|_| elapsed).map_err(|e| (e, elapsed));
            // the observer is someone else's code: its failure must not become this request's
            let told = std::panic::catch_unwind(AssertUnwindSafe(|| observer(&req.url, outcome)));
            if told.is_err() {
                log::error!(target: "net", "the request observer panicked");
            }
        }
        result
    }

    /// Sends the request and follows redirects.
    async fn follow(&self, req: &Request, progress: &Progress) -> Result<Response, NetError> {
        let mut url = parse_url(&req.url)?;
        url.set_fragment(None);
        let mut method = req.method;
        let mut body = req.body.clone().map(Bytes::from);
        let mut headers = req.headers.clone();
        let mut hops = 0u8;
        loop {
            let target = Target::parse(&url, false)?;
            let path = self.path_for(&target.host);
            let may_follow = hops < req.redirects;
            let hop =
                self.hop(&url, &target, &path, method, &headers, body.clone(), req.max_body, may_follow, progress);
            let hop = tokio::select! {
                hop = hop => hop?,
                () = self.path_changed(&target.host, &path) => {
                    return Err(NetError::Connect("the route changed".into()));
                }
            };
            let (next, status) = match hop {
                Hop::Done(response) => return Ok(response),
                Hop::Redirect { to, status } => (to, status),
            };
            progress.hop_done();
            // as browsers do: 303 always continues with GET, 301 and 302 turn a POST into a GET
            let becomes_get = status == 303 || matches!(status, 301 | 302) && method == Method::Post;
            if becomes_get && method != Method::Get {
                method = Method::Get;
                body = None;
                headers.retain(|(n, _)| {
                    !n.eq_ignore_ascii_case("content-type") && !n.eq_ignore_ascii_case("content-length")
                });
            }
            if next.origin() != url.origin() {
                const CREDENTIALS: [&str; 3] = ["authorization", "cookie", "proxy-authorization"];
                headers.retain(|(n, _)| !CREDENTIALS.iter().any(|c| n.eq_ignore_ascii_case(c)));
            }
            url = next;
            url.set_fragment(None);
            hops += 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn hop(
        &self,
        url: &Url,
        target: &Target,
        path: &Path,
        method: Method,
        headers: &[(String, String)],
        body: Option<Bytes>,
        max_body: usize,
        may_follow: bool,
        progress: &Progress,
    ) -> Result<Hop, NetError> {
        let build = || build_request(target, method, headers, body.clone());
        let key = PoolKey { tls: target.tls, host: target.host.clone(), port: target.port, path: path.clone() };
        let (response, conn) = self.exchange(&key, build, progress).await?;
        let (head, incoming) = response.into_parts();
        let status = head.status.as_u16();
        if may_follow && matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = head.headers.get(header::LOCATION).and_then(|v| v.to_str().ok());
            let next = location.and_then(|l| url.join(l).ok()).filter(|u| matches!(u.scheme(), "http" | "https"));
            if let Some(next) = next {
                // the connection is dropped with the unread body: it cannot be reused
                return Ok(Hop::Redirect { to: next, status });
            }
        }
        let wire = read_wire(incoming, &head.headers, max_body).await?;
        let reusable = head.version == hyper::Version::HTTP_11
            && !wants_close(&head.headers)
            && !headers.iter().any(|(n, v)| n.eq_ignore_ascii_case("connection") && v.eq_ignore_ascii_case("close"));
        if reusable {
            self.give_back(key, conn);
        }
        let encoding = head.headers.get(header::CONTENT_ENCODING).and_then(|v| v.to_str().ok()).unwrap_or("");
        let body = decode_body(wire, encoding, max_body).await?;
        let headers = head
            .headers
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
            .collect();
        Ok(Hop::Done(Response { status, headers, body, url: url.to_string() }))
    }

    /// Sends one request, on a pooled connection when there is one. A pooled connection that
    /// fails before a single byte of answer (the server closed it while idle) is replaced by a
    /// new one once; after a partial answer the request may have been acted on, so it is not
    /// sent again.
    async fn exchange(
        &self,
        key: &PoolKey,
        build: impl Fn() -> Result<hyper::Request<Full<Bytes>>, NetError>,
        progress: &Progress,
    ) -> Result<(hyper::Response<Incoming>, Conn), NetError> {
        if let Some(mut conn) = self.take_idle(key) {
            progress.watch(&conn.read);
            let before = conn.read.load(Ordering::Relaxed);
            match conn.sender.send_request(build()?).await {
                Ok(response) => return Ok((response, conn)),
                Err(e) if conn.read.load(Ordering::Relaxed) > before => return Err(hyper_error(e)),
                Err(e) => log::debug!(target: "net", "reused connection to {} failed: {e}", key.host),
            }
        }
        let opened = self.inner.dialer.open(&key.path, &key.host, key.port, key.tls).await?;
        progress.watch(&opened.read);
        let (sender, connection) = http1::Builder::new()
            .title_case_headers(true)
            .handshake(TokioIo::new(opened.io))
            .await
            .map_err(hyper_error)?;
        tokio::spawn(async move {
            if let Err(e) = connection.await {
                log::debug!(target: "net", "connection ended: {e}");
            }
        });
        let mut conn = Conn { sender, read: opened.read };
        let response = conn.sender.send_request(build()?).await.map_err(hyper_error)?;
        Ok((response, conn))
    }

    fn take_idle(&self, key: &PoolKey) -> Option<Conn> {
        let mut pool = self.inner.pool.lock();
        let list = pool.get_mut(key)?;
        while let Some(idle) = list.pop() {
            let fresh = idle.since.elapsed() < self.inner.idle_timeout;
            if fresh && !idle.conn.sender.is_closed() && idle.conn.sender.is_ready() {
                return Some(idle.conn);
            }
        }
        None
    }

    /// Returns a connection to the pool once its dispatcher has finished the last exchange.
    fn give_back(&self, key: PoolKey, mut conn: Conn) {
        if self.inner.max_idle == 0 {
            return;
        }
        let inner: Weak<Inner> = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            if !matches!(timeout(RETURN_WAIT, conn.sender.ready()).await, Ok(Ok(()))) {
                return;
            }
            let Some(inner) = inner.upgrade() else { return };
            // the route may have changed while the body was read
            if inner.route.load().path_for(&key.host) != key.path {
                return;
            }
            let mut pool = inner.pool.lock();
            let timeout = inner.idle_timeout;
            pool.retain(|_, list| {
                list.retain(|idle| idle.since.elapsed() < timeout && !idle.conn.sender.is_closed());
                !list.is_empty()
            });
            let list = pool.entry(key).or_default();
            list.push(Idle { conn, since: Instant::now() });
            if list.len() > inner.max_idle {
                list.remove(0);
            }
        });
    }
}

fn route_for_log(route: &Route) -> String {
    match route {
        Route::Direct => "direct".into(),
        Route::Bypass { strategy } => format!("bypass ({strategy})"),
        Route::Proxy { .. } => route.proxy().map(|p| p.to_string()).unwrap_or_default(),
    }
}

fn wants_close(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::CONNECTION)
        .iter()
        .any(|v| v.to_str().is_ok_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("close"))))
}

fn build_request(
    target: &Target,
    method: Method,
    headers: &[(String, String)],
    body: Option<Bytes>,
) -> Result<hyper::Request<Full<Bytes>>, NetError> {
    let has = |name: &str| headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name));
    let mut builder = hyper::Request::builder().method(method.as_str()).uri(target.path_and_query.as_str());
    if !has("host") {
        builder = builder.header(header::HOST, target.authority.as_str());
    }
    if !has("user-agent") {
        builder = builder.header(header::USER_AGENT, USER_AGENT);
    }
    if !has("accept-encoding") {
        builder = builder.header(header::ACCEPT_ENCODING, ACCEPT_ENCODING);
    }
    for (name, value) in headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    builder.body(Full::new(body.unwrap_or_default())).map_err(|e| NetError::Protocol(format!("invalid request: {e}")))
}

/// Reads the raw body. With a content encoding the compressed size may exceed `max_body` a
/// little; the decoded size is checked separately.
async fn read_wire(mut body: Incoming, headers: &HeaderMap, max_body: usize) -> Result<Vec<u8>, NetError> {
    let encoded =
        headers.get(header::CONTENT_ENCODING).is_some_and(|v| !v.as_bytes().eq_ignore_ascii_case(b"identity"));
    let cap = if encoded { max_body.saturating_add(max_body / 4).saturating_add(64 * 1024) } else { max_body };
    let declared =
        headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|n| n > cap as u64) {
        return Err(NetError::TooLarge);
    }
    let mut wire = Vec::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(hyper_error)?;
        if let Ok(data) = frame.into_data() {
            if wire.len().saturating_add(data.len()) > cap {
                return Err(NetError::TooLarge);
            }
            wire.extend_from_slice(&data);
        }
    }
    Ok(wire)
}

pub(crate) fn hyper_error(e: hyper::Error) -> NetError {
    let text = match std::error::Error::source(&e) {
        Some(cause) => format!("{e}: {cause}"),
        None => e.to_string(),
    };
    if e.is_parse() || e.is_parse_status() || e.is_user() { NetError::Protocol(text) } else { NetError::Connect(text) }
}

impl Http for NetClient {
    fn send(&self, req: Request) -> BoxFuture<'_, Result<Response, NetError>> {
        Box::pin(self.execute(req))
    }
}
