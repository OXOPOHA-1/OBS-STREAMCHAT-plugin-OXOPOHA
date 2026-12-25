//! Test doubles: recorded HTTP answers, a capturing hub client, simple emotes, fixtures.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::Value;
use streamchat_core::clock::ManualClock;
use streamchat_core::hub::{ClientInfo, ClientKind, Subscription};
use streamchat_core::i18n::{self, Lang};
use streamchat_core::model::{Emote, Part};
use streamchat_core::net::{BoxFuture, Http, NetError, Request, Response, RouteWatch, WsConn, WsDial};
use streamchat_core::services::{EmoteBook, NoPrefetch, RawLog};
use streamchat_core::store::MemStore;
use streamchat_core::{Hub, Services};
use tokio::sync::Notify;

/// Wall-clock "now" of the tests (2026-12-04).
pub const NOW: u64 = 1_796_378_400_000;

pub fn ru() {
    crate::register_locales();
    i18n::set_lang(Lang::Ru);
}

// ---- fixtures

fn fixture(name: &str) -> String {
    let path = format!("{}/../../tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn jsonl(name: &str) -> Vec<Value> {
    fixture(name).lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).unwrap()).collect()
}

pub fn history() -> Vec<Value> {
    jsonl("youtube-history.jsonl")
}

pub fn moderated() -> Vec<Value> {
    jsonl("youtube-moderated.jsonl")
}

pub fn items() -> Value {
    serde_json::from_str(&fixture("youtube-items.json")).unwrap()
}

/// Shifts every `timestampUsec` so that the newest one is `ago` ms before [`NOW`].
pub fn fresh(v: &Value, ago: u64) -> Value {
    fn max(v: &Value, m: &mut i64) {
        match v {
            Value::Object(o) => {
                for (k, x) in o {
                    if k == "timestampUsec" {
                        if let Some(n) = x.as_str().and_then(|s| s.parse::<i64>().ok()) {
                            *m = (*m).max(n);
                        }
                    } else {
                        max(x, m);
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|x| max(x, m)),
            _ => {}
        }
    }
    fn shift(v: &mut Value, by: i64) {
        match v {
            Value::Object(o) => {
                for (k, x) in o.iter_mut() {
                    if k == "timestampUsec" {
                        if let Some(n) = x.as_str().and_then(|s| s.parse::<i64>().ok()) {
                            *x = Value::String((n + by).to_string());
                        }
                    } else {
                        shift(x, by);
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| shift(x, by)),
            _ => {}
        }
    }
    let mut m = 0;
    max(v, &mut m);
    let mut out = v.clone();
    shift(&mut out, (NOW - ago) as i64 * 1000 - m);
    out
}

// ---- HTTP

/// One recorded answer.
#[derive(Clone)]
pub struct Reply {
    delay: Duration,
    result: Result<Response, NetError>,
}

impl Reply {
    pub fn json(v: &Value) -> Reply {
        Reply::body(200, v.to_string())
    }

    pub fn body(status: u16, body: impl Into<String>) -> Reply {
        let body: String = body.into();
        Reply {
            delay: Duration::ZERO,
            result: Ok(Response { status, headers: vec![], body: body.into_bytes(), url: String::new() }),
        }
    }

    pub fn status(status: u16) -> Reply {
        Reply::body(status, "")
    }

    pub fn fail(e: NetError) -> Reply {
        Reply { delay: Duration::ZERO, result: Err(e) }
    }

    pub fn after(mut self, delay: Duration) -> Reply {
        self.delay = delay;
        self
    }

    pub fn date(mut self, date: &str) -> Reply {
        if let Ok(r) = &mut self.result {
            r.headers.push(("date".into(), date.into()));
        }
        self
    }
}

struct Route {
    url: String,
    body: Option<String>,
    replies: VecDeque<Reply>,
}

/// Answers requests from a script: the first route whose URL (and body) contains the given text.
/// A route keeps repeating its last answer.
#[derive(Default)]
pub struct FakeHttp {
    routes: Mutex<Vec<Route>>,
    /// Every request with the (Tokio) time it was sent.
    pub sent: Mutex<Vec<(tokio::time::Instant, Request)>>,
}

impl FakeHttp {
    pub fn on(&self, url: &str, body: Option<&str>, replies: Vec<Reply>) {
        self.routes.lock().push(Route { url: url.into(), body: body.map(String::from), replies: replies.into() });
    }

    /// Requests sent to URLs containing `url`, with their times.
    pub fn requests(&self, url: &str) -> Vec<(tokio::time::Instant, Request)> {
        self.sent.lock().iter().filter(|(_, r)| r.url.contains(url)).cloned().collect()
    }

    /// The number of requests sent to URLs containing `url`.
    pub fn count(&self, url: &str) -> usize {
        self.sent.lock().iter().filter(|(_, r)| r.url.contains(url)).count()
    }
}

impl Http for FakeHttp {
    fn send(&self, req: Request) -> BoxFuture<'_, Result<Response, NetError>> {
        let body = req.body.as_deref().map(String::from_utf8_lossy).unwrap_or_default().into_owned();
        let reply = {
            let mut routes = self.routes.lock();
            let route = routes
                .iter_mut()
                .find(|r| req.url.contains(&r.url) && r.body.as_ref().is_none_or(|b| body.contains(b.as_str())));
            route.and_then(|r| if r.replies.len() > 1 { r.replies.pop_front() } else { r.replies.front().cloned() })
        };
        self.sent.lock().push((tokio::time::Instant::now(), req));
        Box::pin(async move {
            let reply = reply.unwrap_or_else(|| Reply::fail(NetError::Connect("no route".into())));
            if !reply.delay.is_zero() {
                tokio::time::sleep(reply.delay).await;
            }
            reply.result
        })
    }
}

struct NoWs;

impl WsDial for NoWs {
    fn connect<'a>(
        &'a self,
        _: &'a str,
        _: &'a [(String, String)],
        _: Duration,
    ) -> BoxFuture<'a, Result<WsConn, NetError>> {
        Box::pin(async { Err(NetError::Connect("no WebSockets in tests".into())) })
    }
}

/// Records reports; [`FakeRoute::switch`] makes `changed()` resolve.
#[derive(Default)]
pub struct FakeRoute {
    pub reports: Mutex<Vec<(String, bool)>>,
    notify: Notify,
}

impl FakeRoute {
    pub fn switch(&self) {
        self.notify.notify_waiters();
    }
}

impl RouteWatch for FakeRoute {
    fn report(&self, url: &str, outcome: Result<Duration, (&NetError, Duration)>) {
        self.reports.lock().push((url.to_string(), outcome.is_ok()));
    }

    fn changed(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.notify.notified())
    }

    fn describe(&self) -> String {
        String::new()
    }
}

#[derive(Default)]
pub struct CaptureRaw(pub Mutex<Vec<(String, String)>>);

impl RawLog for CaptureRaw {
    fn enabled(&self) -> bool {
        true
    }

    fn record(&self, source: &str, payload: &str) {
        self.0.lock().push((source.into(), payload.into()));
    }
}

/// Learns YouTube custom emoji and replaces `:shortcodes:` in text; `words` stands in for a
/// third-party set enabled for YouTube.
#[derive(Default)]
pub struct FakeEmotes {
    pub learned: Mutex<HashMap<String, String>>,
    pub words: Mutex<HashMap<String, String>>,
}

fn replace_words(parts: Vec<Part>, find: impl Fn(&str) -> Option<String>) -> Vec<Part> {
    let mut out = Vec::new();
    for p in parts {
        let Part::Text { v } = p else {
            out.push(p);
            continue;
        };
        let mut text = String::new();
        for (i, word) in v.split(' ').enumerate() {
            if i > 0 {
                text.push(' ');
            }
            match find(word) {
                Some(url) => {
                    out.push(Part::text(std::mem::take(&mut text)));
                    out.push(Part::Emote(Emote { name: word.into(), url, emoji: None, char: None, big: false }));
                }
                None => text.push_str(word),
            }
        }
        out.push(Part::text(text));
    }
    out
}

impl EmoteBook for FakeEmotes {
    fn apply(&self, parts: Vec<Part>, _: Option<&str>) -> Vec<Part> {
        parts
    }
    fn apply_youtube(&self, parts: Vec<Part>) -> Vec<Part> {
        let words = self.words.lock().clone();
        replace_words(parts, |w| words.get(w).cloned())
    }
    fn apply_youtube_shortcodes(&self, parts: Vec<Part>) -> Vec<Part> {
        let learned = self.learned.lock().clone();
        replace_words(parts, |w| learned.get(w).cloned())
    }
    fn learn_youtube(&self, shortcode: &str, url: &str) {
        self.learned.lock().insert(shortcode.into(), url.into());
    }
    fn load_twitch_channel(&self, room_id: &str) -> String {
        room_id.into()
    }
    fn load_kick_channel(&self, user_id: &str) -> String {
        user_id.into()
    }
    fn drop_kick_channel(&self, _: &str) {}
}

/// Everything a test needs, wired into [`Services`]. Must be created inside a Tokio runtime.
pub struct Kit {
    pub svc: Services,
    pub clock: Arc<ManualClock>,
    pub http: Arc<FakeHttp>,
    pub emotes: Arc<FakeEmotes>,
    pub raw: Arc<CaptureRaw>,
    pub route: Arc<FakeRoute>,
}

impl Kit {
    pub fn new() -> Kit {
        ru();
        let clock = ManualClock::new(NOW);
        let rt = tokio::runtime::Handle::current();
        let hub = Hub::new(rt.clone(), clock.clone());
        let (http, emotes, raw, route) = (
            Arc::new(FakeHttp::default()),
            Arc::new(FakeEmotes::default()),
            Arc::new(CaptureRaw::default()),
            Arc::new(FakeRoute::default()),
        );
        let svc = Services {
            hub,
            http: http.clone(),
            ws: Arc::new(NoWs),
            emotes: emotes.clone(),
            pics: Arc::new(NoPrefetch),
            store: Arc::new(MemStore::new()),
            clock: clock.clone(),
            route: route.clone(),
            rawlog: raw.clone(),
            rt,
        };
        Kit { svc, clock, http, emotes, raw, route }
    }

    /// Lets time pass on both clocks, second by second.
    pub async fn pass(&self, seconds: u64) {
        for _ in 0..seconds {
            self.clock.advance(1000);
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// A dock-like page that receives every message and removal.
    pub fn listen(&self) -> Listener {
        let sub = self.svc.hub.subscribe(ClientInfo { kind: ClientKind::Dock, history: false, ..Default::default() });
        Listener { sub, events: Vec::new() }
    }
}

pub struct Listener {
    sub: Subscription,
    events: Vec<(String, Value)>,
}

impl Listener {
    fn drain(&mut self) {
        while let Some(f) = self.sub.try_recv() {
            self.events.push((f.event().to_string(), serde_json::from_str(f.json()).unwrap_or(Value::Null)));
        }
    }

    fn of(&mut self, name: &str) -> Vec<Value> {
        self.drain();
        self.events.iter().filter(|(e, _)| e == name).map(|(_, d)| d.clone()).collect()
    }

    /// Messages pushed so far.
    pub fn pushed(&mut self) -> Vec<Value> {
        self.of("msg")
    }

    pub fn ids(&mut self) -> Vec<String> {
        self.pushed().iter().map(|m| m["id"].as_str().unwrap_or_default().to_string()).collect()
    }

    /// Removals so far (`del` events).
    pub fn removed(&mut self) -> Vec<Value> {
        self.of("del")
    }
}
