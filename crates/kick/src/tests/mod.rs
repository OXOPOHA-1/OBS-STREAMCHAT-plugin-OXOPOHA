//! Test doubles: a recording sink, scripted HTTP, a fake Pusher server, an emote book that logs
//! its calls, and the recorded Kick frames in `tests/fixtures/kick-frames.jsonl`.
// The translation lock is held for a whole test on purpose: the language is process-wide, and each
// test runs on its own runtime thread, so blocking that thread while waiting for the lock is fine.
#![allow(clippy::await_holding_lock)]

mod connection;
mod discovery;
mod frames;
mod live;
mod polling;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use streamchat_core::clock::ManualClock;
use streamchat_core::hub::Hub;
use streamchat_core::i18n::{self, Lang};
use streamchat_core::model::{Message, Part, Platform, Reason, Selector};
use streamchat_core::net::{BoxFuture, Http, NetError, NoRoute, Request, Response, WsConn, WsDial, WsEvent};
use streamchat_core::services::{EmoteBook, Prefetch, RawLog, Services};
use streamchat_core::store::MemStore;
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::api::{ChannelInfo, SubBadge};
use crate::chat::{KickChat, Sink};
use crate::target::KickTarget;

/// Tests compare Russian text, and the language is process-wide: hold this while testing.
pub fn lang(lang: Lang) -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    crate::register_locales();
    i18n::set_lang(lang);
    guard
}

pub fn ru() -> MutexGuard<'static, ()> {
    lang(Lang::Ru)
}

// ---- recorded frames

pub struct Frame {
    pub text: String,
    pub event: String,
    pub data: Value,
}

pub fn frames_all() -> Vec<Frame> {
    let text = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/kick-frames.jsonl"));
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            let event = v["event"].as_str().unwrap().trim_start_matches("App\\Events\\").to_string();
            let data = serde_json::from_str(v["data"].as_str().unwrap()).unwrap();
            Frame { text: l.to_string(), event, data }
        })
        .collect()
}

pub fn frames(name: &str, pred: impl Fn(&Value) -> bool) -> Vec<Frame> {
    frames_all().into_iter().filter(|f| f.event == name && pred(&f.data)).collect()
}

pub fn frame(name: &str, pred: impl Fn(&Value) -> bool) -> Frame {
    frames(name, pred).into_iter().next().unwrap_or_else(|| panic!("no {name} frame in the recording"))
}

pub fn any(_: &Value) -> bool {
    true
}

/// A frame as Pusher sends it: the payload as a JSON string.
pub fn make(event: &str, data: Value, channel: &str) -> String {
    json!({ "event": event, "channel": channel, "data": data.to_string() }).to_string()
}

pub fn text_of(parts: &[Part]) -> String {
    parts
        .iter()
        .filter_map(|p| match p {
            Part::Text { v } => Some(v.as_str()),
            Part::Emote(_) => None,
        })
        .collect()
}

// ---- sink

#[derive(Default)]
pub struct Recorder {
    pub pushed: Mutex<Vec<Message>>,
    pub removed: Mutex<Vec<(Selector, Reason)>>,
    pub cleared: Mutex<Vec<(Platform, String)>>,
}

impl Recorder {
    pub fn pushed(&self) -> Vec<Message> {
        self.pushed.lock().unwrap().clone()
    }
    pub fn removed(&self) -> Vec<(Selector, Reason)> {
        self.removed.lock().unwrap().clone()
    }
    pub fn ids(&self) -> Vec<String> {
        self.pushed().into_iter().map(|m| m.id).collect()
    }
}

impl Sink for Recorder {
    fn push(&self, msg: Message) {
        self.pushed.lock().unwrap().push(msg);
    }
    fn remove(&self, sel: &Selector, reason: Reason) {
        self.removed.lock().unwrap().push((sel.clone(), reason));
    }
    fn clear(&self, platform: Platform, channel: &str) {
        self.cleared.lock().unwrap().push((platform, channel.to_string()));
    }
}

// ---- HTTP

/// One scripted answer: status, headers, body; `None` is a connection failure.
pub type Answer = Option<(u16, Vec<(String, String)>, String)>;

/// Answers by URL: first from the URL's queue of one-off answers, then its standing answer;
/// anything unknown is a 404. Records every request with its (paused-clock) time.
#[derive(Default)]
pub struct FakeHttp {
    pub routes: Mutex<HashMap<String, Answer>>,
    pub queued: Mutex<HashMap<String, VecDeque<Answer>>>,
    pub hits: Mutex<Vec<(String, Instant)>>,
    /// Every request in full (method, headers, body).
    pub requests: Mutex<Vec<Request>>,
    /// Answer times of the next requests, in order (none: at once).
    pub delays: Mutex<VecDeque<Duration>>,
    /// Requests being answered right now, and the most at once.
    pub in_flight: AtomicU32,
    pub max_in_flight: AtomicU32,
}

impl FakeHttp {
    pub fn route(&self, url: &str, status: u16, body: Value) {
        self.route_text(url, status, body.to_string());
    }
    pub fn route_text(&self, url: &str, status: u16, body: String) {
        self.routes.lock().unwrap().insert(url.to_string(), Some((status, vec![], body)));
    }
    pub fn fail(&self, url: &str) {
        self.routes.lock().unwrap().insert(url.to_string(), None);
    }
    /// Answers the next request to `url` once, before its standing answer.
    pub fn queue(&self, url: &str, answer: Answer) {
        self.queued.lock().unwrap().entry(url.to_string()).or_default().push_back(answer);
    }
    pub fn hits(&self, url: &str) -> usize {
        self.hits.lock().unwrap().iter().filter(|(u, _)| u == url).count()
    }
    /// When each request to `url` was made.
    pub fn times(&self, url: &str) -> Vec<Instant> {
        self.hits.lock().unwrap().iter().filter(|(u, _)| u == url).map(|(_, t)| *t).collect()
    }
}

impl Http for FakeHttp {
    fn send(&self, req: Request) -> BoxFuture<'_, Result<Response, NetError>> {
        self.hits.lock().unwrap().push((req.url.clone(), Instant::now()));
        self.requests.lock().unwrap().push(req.clone());
        let queued = self.queued.lock().unwrap().get_mut(&req.url).and_then(VecDeque::pop_front);
        let answer = queued.or_else(|| self.routes.lock().unwrap().get(&req.url).cloned());
        let delay = self.delays.lock().unwrap().pop_front();
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_in_flight.fetch_max(now, Ordering::SeqCst);
        Box::pin(async move {
            if let Some(delay) = delay {
                tokio::time::sleep(delay).await;
            }
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            match answer {
                Some(Some((status, headers, body))) => {
                    Ok(Response { status, headers, body: body.into_bytes(), url: req.url })
                }
                Some(None) => Err(NetError::Connect("refused".into())),
                None => Ok(Response { status: 404, headers: vec![], body: b"{}".to_vec(), url: req.url }),
            }
        })
    }
}

// ---- Pusher

/// One connection to the fake Pusher server.
pub struct PusherConn {
    pub to_client: mpsc::Sender<WsEvent>,
    pub sent: Arc<Mutex<Vec<Value>>>,
    pub closed: Arc<AtomicBool>,
}

impl PusherConn {
    pub async fn recv(&self, frame: impl Into<String>) {
        self.to_client.send(WsEvent::Text(frame.into())).await.unwrap();
    }
    pub fn sent(&self) -> Vec<Value> {
        self.sent.lock().unwrap().clone()
    }
    pub fn subscriptions(&self) -> Vec<String> {
        self.sent()
            .iter()
            .filter(|m| m["event"] == "pusher:subscribe")
            .map(|m| m["data"]["channel"].as_str().unwrap().to_string())
            .collect()
    }
}

/// A Pusher server that greets, confirms every subscription and (optionally) answers pings.
#[derive(Default)]
pub struct FakePusher {
    pub conns: Mutex<Vec<Arc<PusherConn>>>,
    /// Refuse this many connection attempts first.
    pub refuse: AtomicU32,
    /// Do not answer `pusher:ping` (a link that died silently).
    pub deaf: Arc<AtomicBool>,
    /// The only app key accepted (none: any); others get error 4001 and a closed socket.
    pub accept_key: Mutex<Option<String>>,
    /// Every URL dialled.
    pub urls: Mutex<Vec<String>>,
}

impl FakePusher {
    pub fn last(&self) -> Arc<PusherConn> {
        self.conns.lock().unwrap().last().cloned().expect("no connection yet")
    }
    pub fn count(&self) -> usize {
        self.conns.lock().unwrap().len()
    }
    pub fn urls(&self) -> Vec<String> {
        self.urls.lock().unwrap().clone()
    }
}

impl WsDial for FakePusher {
    fn connect<'a>(
        &'a self,
        url: &'a str,
        _: &'a [(String, String)],
        _: Duration,
    ) -> BoxFuture<'a, Result<WsConn, NetError>> {
        Box::pin(async move {
            self.urls.lock().unwrap().push(url.to_string());
            let wrong_key =
                self.accept_key.lock().unwrap().as_ref().is_some_and(|k| !url.contains(&format!("/app/{k}?")));
            if self.refuse.load(Ordering::SeqCst) > 0 {
                self.refuse.fetch_sub(1, Ordering::SeqCst);
                return Err(NetError::Connect("refused".into()));
            }
            let (to_client, incoming) = mpsc::channel(64);
            let (outgoing, mut from_client) = mpsc::channel::<String>(64);
            let conn =
                Arc::new(PusherConn { to_client: to_client.clone(), sent: Arc::default(), closed: Arc::default() });
            self.conns.lock().unwrap().push(conn.clone());
            let deaf = self.deaf.clone();
            tokio::spawn(async move {
                if wrong_key {
                    let error = json!({ "code": 4001, "message": "App key x not in this cluster. Did you forget to specify the cluster when creating the Pusher instance?" });
                    let _ = to_client
                        .send(WsEvent::Text(json!({ "event": "pusher:error", "data": error }).to_string()))
                        .await;
                    let _ = to_client.send(WsEvent::Closed("4001".into())).await;
                    conn.closed.store(true, Ordering::SeqCst);
                    return;
                }
                let hello = json!({ "socket_id": "1.1", "activity_timeout": 120 }).to_string();
                let _ = to_client
                    .send(WsEvent::Text(json!({ "event": "pusher:connection_established", "data": hello }).to_string()))
                    .await;
                while let Some(text) = from_client.recv().await {
                    let m: Value = serde_json::from_str(&text).unwrap();
                    conn.sent.lock().unwrap().push(m.clone());
                    let reply = match m["event"].as_str() {
                        Some("pusher:subscribe") => Some(json!({
                            "event": "pusher_internal:subscription_succeeded",
                            "channel": m["data"]["channel"],
                            "data": "{}",
                        })),
                        Some("pusher:ping") if !deaf.load(Ordering::SeqCst) => {
                            Some(json!({ "event": "pusher:pong", "data": "{}" }))
                        }
                        _ => None,
                    };
                    if let Some(r) = reply {
                        let _ = to_client.send(WsEvent::Text(r.to_string())).await;
                    }
                }
                conn.closed.store(true, Ordering::SeqCst);
            });
            Ok(WsConn { incoming, outgoing })
        })
    }
}

// ---- emotes, pictures, raw log

/// Replaces whole words from a fixed table, per channel key, and logs load/drop calls.
#[derive(Default)]
pub struct FakeEmotes {
    pub words: Mutex<HashMap<String, String>>,
    pub calls: Mutex<Vec<String>>,
    pub keys: Mutex<Vec<Option<String>>>,
}

impl FakeEmotes {
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl EmoteBook for FakeEmotes {
    fn apply(&self, parts: Vec<Part>, channel: Option<&str>) -> Vec<Part> {
        self.keys.lock().unwrap().push(channel.map(str::to_string));
        let words = self.words.lock().unwrap();
        let mut out = Vec::new();
        for p in parts {
            match p {
                Part::Text { v } => {
                    for (i, w) in v.split(' ').enumerate() {
                        if i > 0 {
                            out.push(Part::text(" "));
                        }
                        match words.get(w) {
                            Some(url) => out.push(Part::emote(w, url.as_str())),
                            None => out.push(Part::text(w)),
                        }
                    }
                }
                other => out.push(other),
            }
        }
        out
    }
    fn apply_youtube(&self, parts: Vec<Part>) -> Vec<Part> {
        parts
    }
    fn apply_youtube_shortcodes(&self, parts: Vec<Part>) -> Vec<Part> {
        parts
    }
    fn learn_youtube(&self, _: &str, _: &str) {}
    fn load_twitch_channel(&self, room_id: &str) -> String {
        format!("twitch:{room_id}")
    }
    fn load_kick_channel(&self, user_id: &str) -> String {
        self.calls.lock().unwrap().push(format!("load {user_id}"));
        format!("kick:{user_id}")
    }
    fn drop_kick_channel(&self, user_id: &str) {
        self.calls.lock().unwrap().push(format!("drop {user_id}"));
    }
}

#[derive(Default)]
pub struct Pics(pub Mutex<Vec<(Vec<String>, bool)>>);

impl Prefetch for Pics {
    fn prefetch(&self, urls: Vec<String>, urgent: bool) {
        self.0.lock().unwrap().push((urls, urgent));
    }
}

#[derive(Default)]
pub struct Raw(pub Mutex<Vec<(String, String)>>);

impl RawLog for Raw {
    fn enabled(&self) -> bool {
        true
    }
    fn record(&self, source: &str, payload: &str) {
        self.0.lock().unwrap().push((source.to_string(), payload.to_string()));
    }
}

// ---- assembly

pub const SUB_BADGE_1: &str = "https://files.kick.com/channel_subscriber_badges/1/original";
pub const SUB_BADGE_6: &str = "https://files.kick.com/channel_subscriber_badges/6/original";

pub struct Ctx {
    pub services: Services,
    pub sink: Arc<Recorder>,
    pub http: Arc<FakeHttp>,
    pub pusher: Arc<FakePusher>,
    pub emotes: Arc<FakeEmotes>,
    pub store: Arc<MemStore>,
    pub clock: Arc<ManualClock>,
    pub pics: Arc<Pics>,
    pub raw: Arc<Raw>,
}

/// 2026-10-01 01:30:00 UTC, a few minutes after the recorded chat messages.
pub const NOW: u64 = 1_790_818_200_000;

impl Ctx {
    pub fn new() -> Ctx {
        let clock = ManualClock::new(NOW);
        let hub = Hub::new(Handle::current(), clock.clone());
        let http = Arc::new(FakeHttp::default());
        let pusher = Arc::new(FakePusher::default());
        let emotes = Arc::new(FakeEmotes::default());
        let store = Arc::new(MemStore::new());
        let pics = Arc::new(Pics::default());
        let raw = Arc::new(Raw::default());
        let services = Services {
            hub,
            http: http.clone(),
            ws: pusher.clone(),
            emotes: emotes.clone(),
            pics: pics.clone(),
            store: store.clone(),
            clock: clock.clone(),
            route: Arc::new(NoRoute),
            rawlog: raw.clone(),
            rt: Handle::current(),
        };
        Ctx { services, sink: Arc::default(), http, pusher, emotes, store, clock, pics, raw }
    }

    pub fn chat(&self, slug: &str, chatroom_id: Option<u64>) -> Arc<KickChat> {
        let target = KickTarget { slug: slug.into(), chatroom_id };
        KickChat::with_sink(target, self.services.clone(), self.sink.clone())
    }

    /// A connector for "some-streamer" whose channel is already known, as in the frame tests.
    pub fn known_chat(&self) -> Arc<KickChat> {
        let chat = self.chat("some-streamer", None);
        chat.set_info_for_test(ChannelInfo {
            chatroom_id: 1,
            channel_id: Some(2),
            user_id: Some(3),
            name: None,
            sub_badges: Some(vec![
                SubBadge { months: 1.0, url: SUB_BADGE_1.into() },
                SubBadge { months: 6.0, url: SUB_BADGE_6.into() },
            ]),
            at: NOW,
        });
        chat
    }

    /// Moves both the wall clock and tokio's (paused) clock.
    pub async fn advance(&self, ms: u64) {
        settle().await;
        self.clock.advance(ms);
        tokio::time::advance(Duration::from_millis(ms)).await;
        settle().await;
    }
}

/// Lets spawned tasks run.
pub async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

/// Polls `cond` while letting (paused) time pass, up to `limit` of virtual time.
pub async fn wait_for(limit: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let step = Duration::from_millis(10);
    let mut waited = Duration::ZERO;
    while !cond() {
        if waited >= limit {
            return false;
        }
        tokio::time::sleep(step).await;
        waited += step;
    }
    true
}
