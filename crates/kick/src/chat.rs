//! The Kick connector: finds the channel's chat room, keeps a Pusher WebSocket to it open and
//! recovers messages missed while the connection was down.
//!
//! Life of a connector:
//! 1. **Resolve** the chat room through the REST API (cached in the store; `slug:<room>` skips it).
//!    A 404 is final and retried every 5 minutes, any other failure every minute.
//! 2. **Claim** the room: a second spelling of the same channel waits until the first one stops.
//! 3. **Connect** to Pusher (the app Kick names, see [`crate::realtime`]; looked up again after
//!    Kick rejects the key twice in a row) and subscribe to the chat and channel feeds. Silence is probed with
//!    `pusher:ping`; a dead link is dropped and reconnected with back-off (1, 2, 4, 8, 10 s).
//! 4. After a **reconnect**, the latest messages from the REST API fill the gap.
//! 5. While the live connection **cannot be made** for a while (the status would turn red, for
//!    example when Kick changes its Pusher key again: "App key … not in this cluster"), the chat
//!    is read from the public message list instead ([`crate::poll`]), a few seconds late and
//!    without moderation and gift events, and the status says so. Connection attempts go on; the
//!    first one that works ends the fallback.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use serde_json::{Value, json};
use streamchat_core::hub::Hub;
use streamchat_core::model::{Message, Platform, Reason, Selector, State, Status};
use streamchat_core::net::{NetError, WsConn, WsEvent};
use streamchat_core::services::{Connector, Services};
use streamchat_core::t;
use tokio::sync::oneshot;
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::api::{self, ApiError, ChannelInfo};
use crate::js;
use crate::poll::{self, Window};
use crate::realtime;
use crate::rooms::{self, Claim, RoomKey};
use crate::target::KickTarget;

/// From opening the socket to the chat subscription being confirmed (a VPN or provider may accept
/// the connection and then say nothing).
const OPEN_TIMEOUT: Duration = Duration::from_secs(12);
/// This much silence on a working connection sends a `pusher:ping`…
const IDLE: Duration = Duration::from_secs(20);
/// …and this long without any answer means the link died without closing (Wi-Fi or VPN gone).
const PONG_TIMEOUT: Duration = Duration::from_secs(10);
const FIRST_DELAY: Duration = Duration::from_secs(1);
pub(crate) const MAX_DELAY: Duration = Duration::from_secs(10);
/// Pusher's error for an unknown app key ("App key … not in this cluster")…
const KEY_REJECTED: i64 = 4001;
/// …and how many attempts in a row get it before the key is looked up again.
const KEY_REJECTED_RETRIES: u32 = 2;
/// A connection that lasted this long resets the back-off.
const STABLE: Duration = Duration::from_secs(30);
/// Failed attempts in a row (and at least [`FAILS_ERR_AFTER`]) before the status turns red.
const FAILS_ERR: u32 = 3;
const FAILS_ERR_AFTER: Duration = Duration::from_secs(15);
const FAIL_LOG_EVERY: Duration = Duration::from_secs(5 * 60);
const NOT_FOUND_RETRY: Duration = Duration::from_secs(5 * 60);
const LOOKUP_RETRY: Duration = Duration::from_secs(60);
const INFO_MAX_AGE_MS: u64 = 24 * 3600 * 1000;
/// At most this many link warnings per [`WARN_WINDOW`] go to the log.
const WARN_MAX: u32 = 8;
const WARN_WINDOW: Duration = Duration::from_secs(10 * 60);

/// Where messages and moderation actions go. The hub in production; a recorder in tests.
pub(crate) trait Sink: Send + Sync + 'static {
    fn push(&self, msg: Message);
    fn remove(&self, sel: &Selector, reason: Reason);
    fn clear(&self, platform: Platform, channel: &str);
}

impl Sink for Hub {
    fn push(&self, msg: Message) {
        Hub::push(self, msg);
    }
    fn remove(&self, sel: &Selector, reason: Reason) {
        Hub::remove(self, sel, reason);
    }
    fn clear(&self, platform: Platform, channel: &str) {
        Hub::clear(self, platform, channel);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ids of recently shown messages, the oldest forgotten first.
#[derive(Default)]
pub(crate) struct RecentIds {
    set: HashSet<String>,
    order: VecDeque<String>,
}

impl RecentIds {
    const MAX: usize = 2000;
    const KEEP: usize = 1000;

    /// `true` if the id is new.
    pub fn insert(&mut self, id: &str) -> bool {
        if !self.set.insert(id.to_string()) {
            return false;
        }
        self.order.push_back(id.to_string());
        if self.order.len() > Self::MAX {
            while self.order.len() > Self::KEEP {
                if let Some(old) = self.order.pop_front() {
                    self.set.remove(&old);
                }
            }
        }
        true
    }

    pub fn contains(&self, id: &str) -> bool {
        self.set.contains(id)
    }
}

/// Link warnings with a rate limit, so a flapping connection cannot flood the log.
#[derive(Default)]
struct WarnLog {
    from: Option<Instant>,
    count: u32,
    skipped: u32,
}

/// What the connector knows and remembers. Shared by its tasks.
#[derive(Default)]
pub(crate) struct ChatState {
    pub info: Option<ChannelInfo>,
    /// The chat room id once known.
    pub room: Option<u64>,
    /// The key the emote book gave for this channel.
    pub emote_key_loaded: Option<String>,
    pub seen: RecentIds,
    /// Lower-case name → when a subscription of theirs was seen (ms): one subscription arrives as two events.
    pub subs: HashMap<String, u64>,
    /// Channel-side subscriptions waiting for their chat-side twin.
    pub pending: HashSet<String>,
    /// Counters behind [`KickChat::event_id`].
    pub event_counts: HashMap<String, u32>,
    /// Kick's timestamp of the newest chat message seen (ms).
    pub last_at: i64,
    /// Messages already in the chat before the first connection: not "missed".
    pub old: HashSet<String>,
    pub base_at: i64,
    /// The list of messages from before the first connection was received.
    pub known: bool,
    warn: WarnLog,
}

impl ChatState {
    /// The emote book key of this channel, once its broadcaster is known.
    pub fn emote_key(&self) -> Option<String> {
        self.emote_key_loaded
            .clone()
            .or_else(|| self.info.as_ref().and_then(|i| i.user_id).map(|u| format!("kick:{u}")))
    }
}

/// Connection health, owned by the connection loop.
#[derive(Default)]
struct Link {
    fails: u32,
    fail_from: Option<Instant>,
    fail_log_at: Option<Instant>,
    /// When the link went down (wall clock, ms), for the gap in the reconnect note.
    down_at: Option<u64>,
    ever_ok: bool,
    /// When the first connection was made (wall clock, ms).
    ok_from: u64,
    /// Attempts in a row on which Pusher refused the app key.
    key_rejected: u32,
}

/// How one connection attempt ended.
struct Outcome {
    /// Pusher refused the app key (error 4001: "App key … not in this cluster").
    key_rejected: bool,
    /// When the chat subscription was confirmed; `None` if it never was.
    ok_at: Option<Instant>,
    why: String,
    /// When data stopped arriving (wall clock, ms).
    down_at: u64,
}

/// A status line as shown: state, text, detail.
type ShownStatus = Option<(State, String, Option<String>)>;

static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(1);

/// One watched Kick channel.
pub struct KickChat {
    key: String,
    slug: String,
    manual_id: Option<u64>,
    pub(crate) services: Services,
    pub(crate) sink: Arc<dyn Sink>,
    instance: u64,
    me: Weak<KickChat>,
    stopped: AtomicBool,
    /// Orders status updates against `stop`, so no status survives it; holds the one shown, so
    /// an identical update (the fallback reader's, every 2 s) is not sent again.
    status_gate: Mutex<ShownStatus>,
    tasks: Mutex<Vec<AbortHandle>>,
    /// The fallback reader while it runs; it owns the status line meanwhile.
    fallback: Mutex<Option<AbortHandle>>,
    /// Cuts waits short (see [`Connector::refresh`]).
    wake: tokio::sync::Notify,
    refreshing: AtomicBool,
    /// Back-fills run one after another, in the order of the reconnects: each waits for this
    /// signal of the one queued before it.
    backfill_tail: Mutex<Option<oneshot::Receiver<()>>>,
    state: Mutex<ChatState>,
}

impl KickChat {
    pub fn new(target: KickTarget, services: Services) -> Arc<KickChat> {
        let sink: Arc<dyn Sink> = services.hub.clone();
        KickChat::with_sink(target, services, sink)
    }

    pub(crate) fn with_sink(target: KickTarget, services: Services, sink: Arc<dyn Sink>) -> Arc<KickChat> {
        Arc::new_cyclic(|me| KickChat {
            key: format!("kick:{}", target.slug),
            slug: target.slug,
            manual_id: target.chatroom_id,
            services,
            sink,
            instance: NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed),
            me: me.clone(),
            stopped: AtomicBool::new(false),
            status_gate: Mutex::new(None),
            tasks: Mutex::new(Vec::new()),
            fallback: Mutex::new(None),
            wake: tokio::sync::Notify::new(),
            refreshing: AtomicBool::new(false),
            backfill_tail: Mutex::new(None),
            state: Mutex::new(ChatState::default()),
        })
    }

    pub fn slug(&self) -> &str {
        &self.slug
    }

    pub(crate) fn state(&self) -> MutexGuard<'_, ChatState> {
        lock(&self.state)
    }

    pub(crate) fn this(&self) -> Option<Arc<KickChat>> {
        self.me.upgrade()
    }

    pub(crate) fn now(&self) -> u64 {
        self.services.clock.now_ms()
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    fn room_key(&self, room: u64) -> RoomKey {
        (Arc::as_ptr(&self.services.hub) as *const () as usize, room)
    }

    /// Runs `fut` on the connector's runtime; `stop` ends it.
    pub(crate) fn spawn(&self, fut: impl Future<Output = ()> + Send + 'static) -> Option<AbortHandle> {
        let mut tasks = lock(&self.tasks);
        if self.is_stopped() {
            return None;
        }
        tasks.retain(|t| !t.is_finished());
        let handle = self.services.rt.spawn(fut).abort_handle();
        tasks.push(handle.clone());
        Some(handle)
    }

    pub(crate) fn push(&self, mut msg: Message) {
        if !self.is_stopped() {
            msg.source = self.key.clone();
            self.sink.push(msg);
        }
    }

    pub(crate) fn status(&self, state: State, text: String, detail: Option<String>) {
        let mut shown = lock(&self.status_gate);
        if self.is_stopped() {
            return;
        }
        let next = (state, text, detail);
        if shown.as_ref() == Some(&next) {
            return;
        }
        let st =
            Status::new("kick", self.slug.clone(), next.0, next.1.clone()).detail(next.2.clone().unwrap_or_default());
        self.services.hub.set_status(&self.key, st);
        *shown = Some(next);
    }

    /// A status of the live connection: left out while the fallback reader owns the status line.
    fn link_status(&self, state: State, text: String, detail: Option<String>) {
        if !self.fallback_running() {
            self.status(state, text, detail);
        }
    }

    /// A status of the fallback reader: left out once the live connection took over.
    pub(crate) fn fallback_status(&self, state: State, text: String, detail: Option<String>) {
        if self.fallback_running() {
            self.status(state, text, detail);
        }
    }

    fn drop_status(&self) {
        let mut shown = lock(&self.status_gate);
        *shown = None;
        self.services.hub.drop_status(&self.key);
    }

    /// Waits `d`, or less if [`Connector::refresh`] is called.
    pub(crate) async fn pause(&self, d: Duration) {
        self.pause_until(Instant::now() + d).await;
    }

    pub(crate) async fn pause_until(&self, deadline: Instant) {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {}
            _ = self.wake.notified() => {}
        }
    }

    /// A link warning for the log: at most [`WARN_MAX`] per [`WARN_WINDOW`].
    pub(crate) fn warn(&self, text: &str) {
        let now = Instant::now();
        let mut st = self.state();
        let w = &mut st.warn;
        if w.from.is_none_or(|from| now.duration_since(from) >= WARN_WINDOW) {
            if w.skipped > 0 {
                log::info!(target: "kick", "{}: ({} more link messages skipped)", self.slug, w.skipped);
            }
            *w = WarnLog { from: Some(now), count: 0, skipped: 0 };
        }
        w.count += 1;
        if w.count <= WARN_MAX {
            log::info!(target: "kick", "{}: {text}", self.slug);
        } else {
            w.skipped += 1;
        }
    }

    // ---- channel lookup

    async fn run(self: Arc<Self>) {
        let info = self.resolve_until_found().await;
        let room = info.chatroom_id;
        {
            let mut st = self.state();
            st.info = Some(info.clone());
            st.room = Some(room);
        }
        if !self.claim_room(room).await {
            return;
        }
        if let Some(user) = info.user_id.map(|u| u.to_string()) {
            let key = self.services.emotes.load_kick_channel(&user);
            self.state().emote_key_loaded = Some(key);
            rooms::set_emote_user(self.room_key(room), self.instance, &user);
        }
        self.prefetch_badges();
        let me = self.clone();
        self.spawn(async move { me.refresh_info().await });
        realtime::refresh(&*self.services.http, &*self.services.store, self.now()).await;
        self.connect_loop().await;
    }

    async fn resolve_until_found(&self) -> ChannelInfo {
        loop {
            let err = match self.resolve().await {
                Ok(info) => return info,
                Err(e) => e,
            };
            if err.not_found {
                log::warn!(target: "kick", "{}: channel not found", self.slug);
                self.status(State::Error, t!("Kick.Status.NotFound"), Some(t!("Kick.Status.NotFound.Detail")));
                self.pause(NOT_FOUND_RETRY).await;
                continue;
            }
            log::warn!(target: "kick", "{}: could not get the channel data: {err}", self.slug);
            if err.blocked {
                let detail = t!("Kick.Status.Blocked.Detail", slug = self.slug);
                self.status(State::Error, t!("Kick.Status.Blocked"), Some(detail));
            } else {
                self.status(State::Error, t!("Kick.Status.NoApi"), Some(t!("Kick.Status.NoApi.Detail")));
            }
            self.pause(LOOKUP_RETRY).await;
        }
    }

    async fn resolve(&self) -> Result<ChannelInfo, ApiError> {
        let cached = api::cache_get(&*self.services.store, &self.slug);
        if let Some(id) = self.manual_id {
            let mut info = ChannelInfo::partial_from_cache(cached.as_ref().unwrap_or(&Value::Null));
            info.chatroom_id = id;
            return Ok(info);
        }
        if let Some(info) = cached.as_ref().and_then(ChannelInfo::from_cache) {
            return Ok(info);
        }
        self.status(State::Connecting, t!("Kick.Status.Resolving"), None);
        let info = self.fetch_info().await?;
        api::cache_set(&*self.services.store, &self.slug, &info);
        log::info!(target: "kick", "{}: chatroom {}", self.slug, info.chatroom_id);
        Ok(info)
    }

    /// Looks the channel up, also as `some-streamer` when it was entered as `some_streamer`. "Not found" is
    /// reported only when no spelling exists.
    async fn fetch_info(&self) -> Result<ChannelInfo, ApiError> {
        let mut variants = vec![self.slug.clone()];
        if self.slug.contains('_') {
            variants.push(self.slug.replace('_', "-"));
        }
        let mut err: Option<ApiError> = None;
        for v in variants {
            match api::channel_info(&*self.services.http, &v, self.now()).await {
                Ok(info) => return Ok(info),
                Err(e) => {
                    if err.as_ref().is_none_or(|prev| prev.not_found) {
                        err = Some(e);
                    }
                }
            }
        }
        Err(err.unwrap_or_else(|| ApiError::unreachable("no lookup made")))
    }

    /// Re-reads channel data that is older than a day or lacks the subscriber badges.
    async fn refresh_info(&self) {
        if self.manual_id.is_some() {
            return;
        }
        let stale = self
            .state()
            .info
            .as_ref()
            .map(|c| c.sub_badges.is_none() || self.now().saturating_sub(c.at) >= INFO_MAX_AGE_MS);
        if stale != Some(true) || self.refreshing.swap(true, Ordering::SeqCst) {
            return;
        }
        let result = self.fetch_info().await;
        self.refreshing.store(false, Ordering::SeqCst);
        let Ok(fresh) = result else { return };
        if self.is_stopped() {
            return;
        }
        api::cache_set(&*self.services.store, &self.slug, &fresh);
        if let Some(c) = self.state().info.as_mut() {
            c.sub_badges = fresh.sub_badges.clone();
            c.at = fresh.at;
            c.channel_id = c.channel_id.or(fresh.channel_id);
            c.user_id = c.user_id.or(fresh.user_id);
        }
        self.prefetch_badges();
    }

    /// Downloads the subscriber badge images ahead of time.
    fn prefetch_badges(&self) {
        let urls: Vec<String> = self
            .state()
            .info
            .as_ref()
            .and_then(|i| i.sub_badges.as_ref())
            .map(|b| b.iter().map(|b| b.url.clone()).collect())
            .unwrap_or_default();
        if !urls.is_empty() {
            self.services.pics.prefetch(urls, false);
        }
    }

    /// Waits until no other spelling of this channel holds the room. `false` if stopped meanwhile.
    async fn claim_room(&self, room: u64) -> bool {
        let key = self.room_key(room);
        let mut told = false;
        loop {
            let notified = rooms::changed().notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let claim = rooms::try_claim(key, self.instance);
            // `stop` may have released the room just before the claim above: undo it.
            if self.is_stopped() {
                rooms::release(key, self.instance, &self.services.emotes);
                return false;
            }
            if claim == Claim::Mine {
                return true;
            }
            if !told {
                told = true;
                log::info!(target: "kick", "{}: same chat as another configured channel, not connecting twice", self.slug);
                self.drop_status();
            }
            notified.await;
        }
    }

    // ---- the chat connection

    async fn connect_loop(&self) {
        let mut link = Link::default();
        let mut delay = FIRST_DELAY;
        while !self.is_stopped() {
            let out = self.connect_once(&mut link).await;
            if self.is_stopped() {
                break;
            }
            match out.ok_at {
                Some(ok_at) => {
                    // It worked and dropped: reconnect quickly, unless it keeps dropping.
                    if ok_at.elapsed() > STABLE {
                        delay = FIRST_DELAY;
                    }
                    link.down_at = Some(out.down_at);
                    self.warn(&format!("chat connection lost ({}), reconnecting", out.why));
                    self.link_status(State::Connecting, t!("Kick.Status.Dropped"), None);
                }
                None => self.failed(&mut link, &out.why),
            }
            link.key_rejected = if out.key_rejected { link.key_rejected + 1 } else { 0 };
            if link.key_rejected >= KEY_REJECTED_RETRIES {
                link.key_rejected = 0;
                log::info!(target: "kick", "{}: Kick's chat server refuses the app key, asking Kick for the current one", self.slug);
                realtime::refresh(&*self.services.http, &*self.services.store, self.now()).await;
            }
            self.pause(delay).await;
            delay = (delay * 2).min(MAX_DELAY);
        }
    }

    /// A failed attempt: logged for the first three in a row, then every 5 minutes. A short
    /// outage (network switch) is yellow; a longer one starts the fallback reader, or turns red
    /// with advice when there is none (a hand-entered room without a known channel id).
    fn failed(&self, link: &mut Link, why: &str) {
        let now = Instant::now();
        link.fails += 1;
        if link.fails == 1 {
            link.fail_from = Some(now);
            link.down_at.get_or_insert(self.now());
        }
        let since_first = now.duration_since(link.fail_from.unwrap_or(now));
        if link.fails <= FAILS_ERR || link.fail_log_at.is_some_and(|t| now.duration_since(t) >= FAIL_LOG_EVERY) {
            link.fail_log_at = Some(now);
            let tail = if link.fails > FAILS_ERR {
                format!(", down for {} min", (since_first.as_secs_f64() / 60.0).round())
            } else if link.fails == FAILS_ERR {
                "; from now on logged every 5 minutes".into()
            } else {
                String::new()
            };
            log::warn!(target: "kick", "{}: cannot reach Kick chat ({}): {why} (attempt {}{tail})", self.slug, self.pusher_host(), link.fails);
        }
        if link.fails < FAILS_ERR || since_first < FAILS_ERR_AFTER {
            self.link_status(State::Connecting, t!("Kick.Status.Retrying"), None);
        } else if !self.start_fallback(link) {
            let detail = t!("Kick.Status.Down.Detail", secs = MAX_DELAY.as_secs(), host = self.pusher_host());
            self.link_status(State::Error, t!("Kick.Status.Down"), Some(detail));
        }
    }

    /// The chat server's host name, named in the status line when it cannot be reached.
    pub(crate) fn pusher_host(&self) -> String {
        realtime::current(&*self.services.store).host()
    }

    fn fallback_running(&self) -> bool {
        lock(&self.fallback).as_ref().is_some_and(|h| !h.is_finished())
    }

    /// Starts reading the message list while the live connection is down; `true` if it runs.
    /// It shows what was written since the chat was last followed, or (never connected) only
    /// what comes after its first read.
    fn start_fallback(&self, link: &Link) -> bool {
        if self.fallback_running() {
            return true;
        }
        let (channel_id, since) = {
            let st = self.state();
            let since = if st.last_at != 0 {
                Some(st.last_at)
            } else if st.base_at != 0 {
                Some(st.base_at)
            } else {
                link.ever_ok.then(|| link.ok_from as i64 - 5000)
            };
            (st.info.as_ref().and_then(|i| i.channel_id), since)
        };
        let (Some(channel_id), Some(me)) = (channel_id, self.this()) else { return false };
        let window = since.map_or_else(Window::default, Window::since);
        let mut slot = lock(&self.fallback);
        *slot = self.spawn(async move { me.read_loop(channel_id, window).await });
        slot.is_some()
    }

    /// Ends the fallback reader; `true` if it was running.
    fn stop_fallback(&self) -> bool {
        let Some(handle) = lock(&self.fallback).take() else { return false };
        handle.abort();
        true
    }

    async fn connect_once(&self, link: &mut Link) -> Outcome {
        if link.fails == 0 {
            self.link_status(State::Connecting, t!("Kick.Status.Connecting"), None);
        }
        let opened = Instant::now();
        let app = realtime::current(&*self.services.store);
        let mut conn = match self.services.ws.connect(&app.url(), &[], OPEN_TIMEOUT).await {
            Ok(conn) => conn,
            Err(e) => {
                let why = match e {
                    NetError::Timeout { .. } => {
                        format!("connection not established within {} s", OPEN_TIMEOUT.as_secs())
                    }
                    other => other.to_string(),
                };
                return Outcome { key_rejected: false, ok_at: None, why, down_at: self.now() };
            }
        };
        let room = self.state().room.unwrap_or_default();
        let chat = format!("chatrooms.{room}.v2");
        let mut last_rx = Instant::now();
        let mut last_rx_wall = self.now();
        let mut ping_at: Option<Instant> = None;
        let mut ok_at: Option<Instant> = None;
        let mut hello = false;
        let mut key_rejected = false;
        let mut why = String::new();
        loop {
            let deadline = match (ok_at, ping_at) {
                (None, _) => opened + OPEN_TIMEOUT,
                (Some(_), Some(p)) => p + PONG_TIMEOUT,
                (Some(_), None) => last_rx + IDLE,
            };
            let event = tokio::select! {
                ev = conn.next() => ev,
                _ = tokio::time::sleep_until(deadline) => {
                    if ok_at.is_none() {
                        if why.is_empty() {
                            why = format!("server did not answer within {} s", OPEN_TIMEOUT.as_secs());
                        }
                        return Outcome { key_rejected, ok_at, why, down_at: self.now() };
                    }
                    if ping_at.is_some() {
                        let silent = Instant::now().duration_since(last_rx).as_secs_f64().round();
                        why = format!("{silent} s without data, no answer to ping");
                        return Outcome { key_rejected, ok_at, why, down_at: last_rx_wall };
                    }
                    ping_at = Some(Instant::now());
                    send(&conn, json!({ "event": "pusher:ping", "data": {} })).await;
                    continue;
                }
            };
            let text = match event {
                WsEvent::Text(text) => text,
                WsEvent::Closed(reason) => {
                    let reason = if reason.is_empty() { "no reason given".to_string() } else { reason };
                    if why.is_empty() {
                        why = if ok_at.is_some() || hello {
                            format!("connection closed ({reason})")
                        } else {
                            format!("server closed the connection ({reason})")
                        };
                    }
                    return Outcome { key_rejected, ok_at, why, down_at: self.now() };
                }
            };
            last_rx = Instant::now();
            last_rx_wall = self.now();
            ping_at = None;
            self.services.raw("kick", || text.clone());
            let Ok(m) = serde_json::from_str::<Value>(&text) else { continue };
            match m.get("event").and_then(Value::as_str) {
                Some("pusher:connection_established") => {
                    hello = true;
                    let channel_id = self.state().info.as_ref().and_then(|i| i.channel_id);
                    let mut channels = vec![chat.clone(), format!("chatroom_{room}")];
                    // channel.N: stream start and end; channel_N: Kicks, subscriptions.
                    if let Some(id) = channel_id {
                        channels.push(format!("channel.{id}"));
                        channels.push(format!("channel_{id}"));
                    }
                    for channel in channels {
                        send(&conn, json!({ "event": "pusher:subscribe", "data": { "auth": "", "channel": channel } }))
                            .await;
                    }
                }
                Some("pusher:ping") => send(&conn, json!({ "event": "pusher:pong", "data": {} })).await,
                Some("pusher:pong") => {}
                Some("pusher_internal:subscription_succeeded") => {
                    if m.get("channel").and_then(Value::as_str) == Some(chat.as_str()) && ok_at.is_none() {
                        ok_at = Some(Instant::now());
                        self.connected(link);
                    }
                }
                Some("pusher:error") => {
                    key_rejected |= pusher_error_code(m.get("data")) == Some(KEY_REJECTED);
                    let detail = match m.get("data") {
                        Some(Value::String(s)) => s.clone(),
                        other => other.map(Value::to_string).unwrap_or_else(|| "undefined".into()),
                    };
                    let text = format!("chat server error: {detail}");
                    if ok_at.is_some() {
                        self.warn(&text);
                    } else {
                        why = text;
                    }
                }
                _ => self.handle_frame(&text),
            }
        }
    }

    /// The chat subscription is confirmed.
    fn connected(&self, link: &mut Link) {
        let fails = std::mem::take(&mut link.fails);
        let after_fallback = self.stop_fallback();
        self.status(State::Ok, t!("Kick.Status.Connected"), Some(format!("kick.com/{}", self.slug)));
        // Emotes that failed to load during an outage get another chance.
        // The broadcaster may have become known only now (an old cache entry refreshed in the
        // background): the room then also learns whose emote set to drop when it is left.
        let (user, room) = {
            let st = self.state();
            (st.info.as_ref().and_then(|i| i.user_id), st.room)
        };
        if let Some(user) = user.map(|u| u.to_string()) {
            let key = self.services.emotes.load_kick_channel(&user);
            self.state().emote_key_loaded = Some(key);
            if let Some(room) = room {
                rooms::set_emote_user(self.room_key(room), self.instance, &user);
            }
        }
        let Some(me) = self.this() else { return };
        if !link.ever_ok {
            link.ever_ok = true;
            link.ok_from = self.now();
            link.down_at = None;
            let after = if fails > 0 { format!(" (after {fails} failed attempts)") } else { String::new() };
            log::info!(target: "kick", "{}: chat connected{after}", self.slug);
            if !after_fallback {
                self.spawn(async move { me.baseline().await });
                return;
            }
            // The fallback reader followed the chat until now: only its last moments are missing.
        }
        // Reconnected: load what was written meanwhile. The boundary is taken now, by Kick's
        // clock (the newest message seen): a live message after the reconnect may arrive before
        // Kick's answer and must not move it.
        let since = {
            let st = self.state();
            if st.last_at != 0 {
                st.last_at
            } else if st.base_at != 0 {
                st.base_at
            } else if st.known {
                0
            } else {
                link.ok_from as i64 - 5000
            }
        };
        let gap = link.down_at.take().map_or(0.0, |d| (self.now().saturating_sub(d) as f64 / 1000.0).round());
        let mut note = String::from("chat reconnected");
        if fails > 0 {
            note.push_str(&format!(" after {fails} failed attempts"));
        }
        if gap > 0.0 {
            note.push_str(&format!(", down for ~{gap} s"));
        }
        me.queue_backfill(since, note);
    }

    /// Runs a back-fill after the ones queued before it.
    pub(crate) fn queue_backfill(self: &Arc<Self>, since: i64, note: String) {
        let (done, done_rx) = oneshot::channel();
        let previous = lock(&self.backfill_tail).replace(done_rx);
        let me = self.clone();
        self.spawn(async move {
            if let Some(previous) = previous {
                // An error only means the previous one was cancelled: go ahead.
                let _ = previous.await;
            }
            me.backfill(since, &note).await;
            let _ = done.send(());
        });
    }

    /// Remembers what was in the chat at the first connection: that is not "missed".
    async fn baseline(&self) {
        let Some(channel_id) = self.state().info.as_ref().and_then(|i| i.channel_id) else { return };
        let Ok(list) = api::recent_messages(&*self.services.http, channel_id).await else { return };
        let mut st = self.state();
        for m in &list {
            let Some(id) = js::truthy_text(m.get("id")) else { continue };
            st.old.insert(id);
            let at = js::str_of(m.get("created_at")).and_then(js::parse_date_ms).unwrap_or(0);
            st.base_at = st.base_at.max(at);
        }
        st.known = true;
    }

    /// Shows messages written while the connection was down (Kick keeps only the latest 25).
    pub(crate) async fn backfill(&self, since: i64, note: &str) {
        if self.is_stopped() {
            return;
        }
        let Some(channel_id) = self.state().info.as_ref().and_then(|i| i.channel_id) else {
            self.warn(note);
            return;
        };
        let list = match api::recent_messages(&*self.services.http, channel_id).await {
            Ok(list) => list,
            Err(e) => {
                self.warn(&format!("{note}; could not load missed messages: {e}"));
                return;
            }
        };
        if self.is_stopped() {
            return;
        }
        let fresh: Vec<Value> = {
            let st = self.state();
            list.iter()
                .filter(|m| {
                    js::truthy_text(m.get("id")).is_some_and(|id| !st.seen.contains(&id) && !st.old.contains(&id))
                        && js::str_of(m.get("created_at")).and_then(js::parse_date_ms).unwrap_or(0) >= since - 1000
                })
                .rev()
                .cloned()
                .collect()
        };
        for mut m in fresh.iter().cloned() {
            poll::normalize_metadata(&mut m);
            self.on_chat(&m);
        }
        let more = since != 0 && list.len() >= poll::HISTORY_SIZE && fresh.len() == list.len();
        let tail = if more { " (Kick returns only the latest 25, some may be lost)" } else { "" };
        self.warn(&format!("{note}; missed messages loaded: {}{tail}", fresh.len()));
    }

    #[cfg(test)]
    pub(crate) fn set_info_for_test(&self, info: ChannelInfo) {
        let mut st = self.state();
        st.room = Some(info.chatroom_id);
        st.info = Some(info);
    }
}

/// The `code` of a `pusher:error`, whose `data` may be an object or JSON text.
pub(crate) fn pusher_error_code(data: Option<&Value>) -> Option<i64> {
    let parsed;
    let data = match data? {
        Value::String(text) => {
            parsed = serde_json::from_str::<Value>(text).ok()?;
            &parsed
        }
        other => other,
    };
    data.get("code")?.as_i64()
}

async fn send(conn: &WsConn, frame: Value) {
    conn.send(frame.to_string()).await;
}

impl Connector for KickChat {
    fn key(&self) -> &str {
        &self.key
    }

    fn start(self: Arc<Self>) {
        let me = self.clone();
        self.spawn(async move { me.run().await });
    }

    fn stop(&self) {
        {
            let mut tasks = lock(&self.tasks);
            self.stopped.store(true, Ordering::SeqCst);
            for t in tasks.drain(..) {
                t.abort();
            }
        }
        self.stop_fallback();
        let room = self.state().room;
        if let Some(room) = room {
            rooms::release(self.room_key(room), self.instance, &self.services.emotes);
        }
        self.drop_status();
    }

    /// Cuts any wait short (lookup retry, reconnect back-off) and re-reads stale channel data.
    fn refresh(&self) {
        self.wake.notify_waiters();
        if let Some(me) = self.this() {
            self.spawn(async move { me.refresh_info().await });
        }
    }
}
