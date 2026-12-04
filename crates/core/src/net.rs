//! Network interfaces.
//!
//! Connectors talk to the outside world only through these traits. The real implementation lives
//! in `streamchat-net` (TLS, proxies, the throttling workaround); tests plug in recorded answers.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use tokio::sync::mpsc;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The browser-like User-Agent every request uses unless it sets its own.
pub const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
        }
    }
}

/// How urgently a request is needed: implementations may queue or throttle `Low` work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Low,
    Normal,
}

#[derive(Clone, Debug)]
pub struct Request {
    pub method: Method,
    pub url: String,
    /// Extra headers. `User-Agent`, `Accept-Encoding` and `Host` are added by the client.
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// Total time allowed, connect included.
    pub timeout: Duration,
    /// The response body is cut off with [`NetError::TooLarge`] beyond this many bytes.
    pub max_body: usize,
    /// Follow up to this many redirects (`0` = return the 3xx as is).
    pub redirects: u8,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Request {
        Request {
            method: Method::Get,
            url: url.into(),
            headers: Vec::new(),
            body: None,
            timeout: Duration::from_secs(20),
            max_body: 16 << 20,
            redirects: 10,
        }
    }

    pub fn post(url: impl Into<String>, body: impl Into<Vec<u8>>) -> Request {
        Request { method: Method::Post, body: Some(body.into()), ..Request::get(url) }
    }

    /// A POST with a JSON body and the matching `Content-Type`.
    pub fn post_json(url: impl Into<String>, body: &impl serde::Serialize) -> Request {
        Request::post(url, serde_json::to_vec(body).unwrap_or_default()).header("Content-Type", "application/json")
    }

    pub fn method(mut self, method: Method) -> Request {
        self.method = method;
        self
    }

    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Request {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Request {
        self.timeout = timeout;
        self
    }

    pub fn max_body(mut self, bytes: usize) -> Request {
        self.max_body = bytes;
        self
    }

    pub fn redirects(mut self, n: u8) -> Request {
        self.redirects = n;
        self
    }
}

/// A complete response. Any status is a successful result: "404" is data, not an error.
#[derive(Clone, Debug, Default)]
pub struct Response {
    pub status: u16,
    /// Header names are lower-case.
    pub headers: Vec<(String, String)>,
    /// Decoded body (gzip, deflate and brotli are handled by the client).
    pub body: Vec<u8>,
    /// The URL that produced this response, after redirects.
    pub url: String,
}

impl Response {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn text(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.body)
    }

    /// Parses the body as JSON, turning a non-2xx status into [`NetError::Status`].
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, NetError> {
        if !self.ok() {
            return Err(NetError::Status(self.status));
        }
        serde_json::from_slice(&self.body).map_err(|e| NetError::Protocol(format!("bad JSON: {e}")))
    }
}

/// Why a request produced no response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    /// The time ran out. `received` says whether any bytes arrived: "slow" versus "dead".
    Timeout {
        received: bool,
    },
    /// DNS, TCP or proxy tunnel failure.
    Connect(String),
    Tls(String),
    /// The body exceeded `max_body`.
    TooLarge,
    /// A non-2xx status where only success is useful (see [`Response::json`]).
    Status(u16),
    /// The peer answered with something that is not valid HTTP/WebSocket/JSON.
    Protocol(String),
    /// The URL is malformed or not allowed.
    BadUrl(String),
}

impl NetError {
    /// `true` when the server was reached but the data came too slowly.
    pub fn is_slow(&self) -> bool {
        matches!(self, NetError::Timeout { received: true })
    }

    /// `true` when nothing suggests the server could be reached at all.
    pub fn is_connection(&self) -> bool {
        matches!(self, NetError::Timeout { received: false } | NetError::Connect(_) | NetError::Tls(_))
    }
}

impl std::fmt::Display for NetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NetError::Timeout { received: true } => f.write_str("timed out while receiving"),
            NetError::Timeout { received: false } => f.write_str("timed out, no answer"),
            NetError::Connect(e) => write!(f, "connection failed: {e}"),
            NetError::Tls(e) => write!(f, "TLS failed: {e}"),
            NetError::TooLarge => f.write_str("response too large"),
            NetError::Status(s) => write!(f, "HTTP {s}"),
            NetError::Protocol(e) => write!(f, "bad response: {e}"),
            NetError::BadUrl(e) => write!(f, "bad URL: {e}"),
        }
    }
}

impl std::error::Error for NetError {}

/// An HTTP client.
pub trait Http: Send + Sync + 'static {
    fn send(&self, req: Request) -> BoxFuture<'_, Result<Response, NetError>>;
}

/// Convenience calls on any [`Http`].
pub trait HttpExt: Http {
    /// GET returning the response whatever its status.
    fn get(&self, url: &str) -> BoxFuture<'_, Result<Response, NetError>> {
        self.send(Request::get(url))
    }

    /// GET + JSON; a non-2xx status becomes [`NetError::Status`].
    fn get_json<'a, T: serde::de::DeserializeOwned + Send + 'a>(
        &'a self,
        req: Request,
    ) -> BoxFuture<'a, Result<T, NetError>> {
        Box::pin(async move { self.send(req).await?.json() })
    }
}

impl<H: Http + ?Sized> HttpExt for H {}

/// What a WebSocket delivers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WsEvent {
    Text(String),
    /// The connection ended; the text says why when it is known. Always the last event.
    Closed(String),
}

/// An open WebSocket: read from `incoming`, write text frames to `outgoing`.
/// Dropping it closes the connection. Protocol pings are answered by the implementation.
pub struct WsConn {
    pub incoming: mpsc::Receiver<WsEvent>,
    pub outgoing: mpsc::Sender<String>,
}

impl WsConn {
    /// Sends a text frame; `false` if the connection is gone.
    pub async fn send(&self, text: impl Into<String>) -> bool {
        self.outgoing.send(text.into()).await.is_ok()
    }

    /// The next event; `Closed` forever once the connection ended.
    pub async fn next(&mut self) -> WsEvent {
        self.incoming.recv().await.unwrap_or_else(|| WsEvent::Closed(String::new()))
    }
}

/// Opens WebSockets.
pub trait WsDial: Send + Sync + 'static {
    /// Connects and completes the handshake within `timeout`.
    fn connect<'a>(
        &'a self,
        url: &'a str,
        headers: &'a [(String, String)],
        timeout: Duration,
    ) -> BoxFuture<'a, Result<WsConn, NetError>>;
}

/// Feedback for the route supervisor: connectors report how requests to throttled services went,
/// and learn when the route changed so they can retry at once instead of waiting out a back-off.
pub trait RouteWatch: Send + Sync + 'static {
    /// A request finished: `Ok(ms)` or the error with the time it took.
    fn report(&self, url: &str, outcome: Result<Duration, (&NetError, Duration)>);
    /// Resolves when the route changes. Cancel-safe.
    fn changed(&self) -> BoxFuture<'_, ()>;
    /// Short human description of the current route for status lines ("" when direct).
    fn describe(&self) -> String;
}

/// A route watcher for setups without route switching (tests, plain networks).
pub struct NoRoute;

impl RouteWatch for NoRoute {
    fn report(&self, _: &str, _: Result<Duration, (&NetError, Duration)>) {}

    fn changed(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::pending())
    }

    fn describe(&self) -> String {
        String::new()
    }
}
