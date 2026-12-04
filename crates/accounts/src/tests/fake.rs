//! A scripted [`Http`]: answers by method and URL (query ignored) and records every request.

use std::time::Duration;

use parking_lot::Mutex;
use serde_json::Value;
use streamchat_core::net::{BoxFuture, Http, Method, NetError, Request, Response};
use tokio::time::Instant;

/// A request as the fake saw it.
#[derive(Clone, Debug)]
pub struct Logged {
    pub method: Method,
    pub url: String,
    pub body: String,
    pub headers: Vec<(String, String)>,
    pub at: Instant,
}

impl Logged {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// One scripted answer.
#[derive(Clone, Debug)]
pub struct Reply {
    result: Result<Response, NetError>,
    delay: Duration,
}

impl Reply {
    pub fn json(status: u16, body: Value) -> Reply {
        let body = if body.is_null() { Vec::new() } else { serde_json::to_vec(&body).unwrap() };
        let response = Response { status, body, ..Response::default() };
        Reply { result: Ok(response), delay: Duration::ZERO }
    }

    pub fn error(e: NetError) -> Reply {
        Reply { result: Err(e), delay: Duration::ZERO }
    }

    pub fn delay(mut self, delay: Duration) -> Reply {
        self.delay = delay;
        self
    }

    pub fn header(mut self, name: &str, value: &str) -> Reply {
        if let Ok(r) = &mut self.result {
            r.headers.push((name.to_ascii_lowercase(), value.to_string()));
        }
        self
    }
}

type Route = Box<dyn FnMut(&Logged) -> Reply + Send>;

/// Answers in order, repeating the last answer forever.
pub fn seq(replies: Vec<Reply>) -> impl FnMut(&Logged) -> Reply + Send {
    let mut replies = std::collections::VecDeque::from(replies);
    move |_| if replies.len() > 1 { replies.pop_front().unwrap() } else { replies.front().cloned().unwrap() }
}

#[derive(Default)]
pub struct FakeHttp {
    routes: Mutex<Vec<(Method, String, Route)>>,
    log: Mutex<Vec<Logged>>,
}

impl FakeHttp {
    pub fn new() -> std::sync::Arc<FakeHttp> {
        std::sync::Arc::new(FakeHttp::default())
    }

    /// Answers `method url` with `route`, replacing an earlier route for the same pair.
    pub fn on(&self, method: Method, url: &str, route: impl FnMut(&Logged) -> Reply + Send + 'static) {
        let mut routes = self.routes.lock();
        routes.retain(|(m, u, _)| !(*m == method && u == url));
        routes.push((method, url.to_string(), Box::new(route)));
    }

    /// Like [`FakeHttp::on`], but keeps a route the test already set.
    pub fn on_default(&self, method: Method, url: &str, route: impl FnMut(&Logged) -> Reply + Send + 'static) {
        let mut routes = self.routes.lock();
        if !routes.iter().any(|(m, u, _)| *m == method && u == url) {
            routes.push((method, url.to_string(), Box::new(route)));
        }
    }

    pub fn all(&self) -> Vec<Logged> {
        self.log.lock().clone()
    }

    /// The requests to `method url` (query ignored), oldest first.
    pub fn requests(&self, method: Method, url: &str) -> Vec<Logged> {
        self.all().into_iter().filter(|r| r.method == method && path(&r.url) == url).collect()
    }
}

fn path(url: &str) -> &str {
    url.split_once('?').map_or(url, |(p, _)| p)
}

impl Http for FakeHttp {
    fn send(&self, req: Request) -> BoxFuture<'_, Result<Response, NetError>> {
        let logged = Logged {
            method: req.method,
            url: req.url.clone(),
            body: String::from_utf8_lossy(req.body.as_deref().unwrap_or_default()).into_owned(),
            headers: req.headers.clone(),
            at: Instant::now(),
        };
        let reply = {
            let mut routes = self.routes.lock();
            match routes.iter_mut().find(|(m, u, _)| *m == req.method && u == path(&req.url)) {
                Some((_, _, route)) => route(&logged),
                None => Reply::json(404, serde_json::json!({ "status": 404, "message": "not scripted" })),
            }
        };
        self.log.lock().push(logged);
        Box::pin(async move {
            tokio::time::sleep(reply.delay).await;
            reply.result
        })
    }
}
