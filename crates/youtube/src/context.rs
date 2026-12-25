//! State shared by every YouTube connector of one app: the InnerTube client identity, YouTube's
//! clock, which broadcasts are being read and by whom, and the record of what was shown.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_core::i18n::{self, Lang};
use streamchat_core::net::{Request, Response};
use streamchat_core::{Connector, Services};
use tokio::sync::{Notify, watch};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::channel::{ChannelInner, ChannelWatcher};
use crate::input::{ChannelEntry, Target};
use crate::seen::SeenBook;
use crate::texts::Problem;
use crate::video::VideoWatcher;
use crate::web::{at, parse_http_date, scrape_quoted, truthy, truthy_text};

pub(crate) const YT: &str = "https://www.youtube.com";
/// Sent with every request: no cookie-consent interstitial.
const COOKIE: &str = "SOCS=CAI; CONSENT=YES+1";
/// The web client version until a chat page tells the current one.
const DEFAULT_CLIENT_VERSION: &str = "2.20260925.01.00";
/// Throttled connections deliver slowly: give InnerTube answers time.
const INNERTUBE_TIMEOUT: Duration = Duration::from_secs(25);
const CHAT_PAGE_TIMEOUT: Duration = Duration::from_secs(30);
/// Name of the shown-items record in the store.
const SEEN_STORE: &str = "yt-seen";
/// A newly shown item reaches the disk this soon (a hard exit must not show it twice).
const SEEN_SAVE_SOON: Duration = Duration::from_secs(2);
/// A chat that is merely alive is recorded this lazily.
const SEEN_SAVE_LATER: Duration = Duration::from_secs(30);

/// How the app currently reaches YouTube; it decides what a connection problem is blamed on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RouteKind {
    /// Directly, or nothing is known.
    #[default]
    Direct,
    /// Directly, with the throttling workaround (split TLS ClientHello).
    Bypass,
    /// Through a proxy or VPN app (configured, system-wide or found on a local port).
    Proxy,
}

/// The client identity InnerTube expects, refreshed from every chat page.
struct ClientId {
    version: String,
    key: Option<String>,
}

/// The `hl` value and the `Accept-Language` header for a language of the plugin. YouTube writes the
/// headers of memberships and gifts and the badge names in it; the pages show them as they come.
fn youtube_language(lang: Lang) -> (&'static str, &'static str) {
    match lang {
        Lang::En => ("en", "en-US,en;q=0.9"),
        Lang::Ru => ("ru", "ru-RU,ru;q=0.9,en;q=0.8"),
        Lang::Uk => ("uk", "uk-UA,uk;q=0.9,en;q=0.8"),
    }
}

/// What the player says about a video.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct VideoInfo {
    pub title: String,
    pub author: String,
    /// Absent when the video does not exist, or when the player tells nothing about it
    /// (then there is a `refusal`).
    pub channel_id: Option<String>,
    /// Why YouTube told nothing about the video, in its own words: it wants a viewer who is signed
    /// in (an age restriction, a members-only or private video, a check for robots). The broadcast
    /// may well be live.
    pub refusal: Option<String>,
    pub live: bool,
    pub upcoming: bool,
    /// A broadcast (live or past), as opposed to an ordinary upload.
    pub stream: bool,
}

struct SeenState {
    book: SeenBook,
    dirty: bool,
    /// A save is due within [`SEEN_SAVE_SOON`].
    soon: bool,
    timer: Option<AbortHandle>,
}

/// The shared YouTube context. Create one per app with [`YouTube::new`] and make connectors with
/// [`YouTube::connector`].
pub struct YouTube {
    pub(crate) svc: Services,
    client: Mutex<ClientId>,
    /// YouTube's clock minus ours, from the `Date` header of its answers. Message times are
    /// compared with YouTube's clock: the computer's may be minutes off.
    skew: AtomicI64,
    route: Mutex<RouteKind>,
    /// Which channel watcher polls a channel, so a channel entered in several forms is polled once.
    pub(crate) owners: Mutex<HashMap<String, Weak<ChannelInner>>>,
    /// Fires when a watcher gave its channel up: another entry of that channel can take over.
    pub(crate) released: Notify,
    /// The channel ids of what was entered, by connector key.
    channels: Mutex<HashMap<String, String>>,
    /// Broadcasts whose chat is being read, with the token of the reader.
    reading: Mutex<HashMap<String, u64>>,
    /// Fires when a chat reader starts or ends.
    pub(crate) reading_changed: Notify,
    tokens: AtomicU64,
    seen: Mutex<SeenState>,
    /// Orders the background saves: an older snapshot never overwrites a newer one.
    seen_version: AtomicU64,
    seen_written: Mutex<u64>,
    me: Weak<YouTube>,
}

impl YouTube {
    /// Creates the context and loads the record of shown items from `services.store`.
    pub fn new(svc: Services) -> Arc<YouTube> {
        let now = svc.clock.now_ms();
        let book = svc.store.load(SEEN_STORE).map(|v| SeenBook::from_json(&v, now)).unwrap_or_default();
        Arc::new_cyclic(|me| YouTube {
            svc,
            client: Mutex::new(ClientId { version: DEFAULT_CLIENT_VERSION.into(), key: None }),
            skew: AtomicI64::new(0),
            route: Mutex::new(RouteKind::Direct),
            owners: Mutex::new(HashMap::new()),
            released: Notify::new(),
            channels: Mutex::new(HashMap::new()),
            reading: Mutex::new(HashMap::new()),
            reading_changed: Notify::new(),
            tokens: AtomicU64::new(1),
            seen: Mutex::new(SeenState { book, dirty: false, soon: false, timer: None }),
            seen_version: AtomicU64::new(0),
            seen_written: Mutex::new(0),
            me: me.clone(),
        })
    }

    /// A connector for a parsed YouTube field.
    pub fn connector(self: &Arc<Self>, target: Target) -> Arc<dyn Connector> {
        match target {
            Target::Video(id) => self.video(&id),
            Target::Channel(entry) => self.channel(entry),
        }
    }

    /// Watches a channel for broadcasts (`youtube:ch:…`).
    pub fn channel(self: &Arc<Self>, entry: ChannelEntry) -> Arc<ChannelWatcher> {
        ChannelWatcher::new(self.clone(), entry)
    }

    /// Reads one broadcast entered as a link (`youtube:v:<id>`).
    pub fn video(self: &Arc<Self>, video_id: &str) -> Arc<VideoWatcher> {
        VideoWatcher::new(self.clone(), video_id)
    }

    /// Tells how YouTube is reached now, for the wording of connection problems.
    pub fn set_route_kind(&self, kind: RouteKind) {
        *self.route.lock() = kind;
    }

    pub(crate) fn route_kind(&self) -> RouteKind {
        *self.route.lock()
    }

    /// The [`streamchat_core::Message::source`] values of messages that come from the entry with
    /// this connector key, as far as they are known by now: one channel can be entered in several
    /// forms, and its messages carry the channel id whichever of them reads the chat.
    pub fn sources_of(&self, key: &str) -> Vec<String> {
        let channel = self.channels.lock().get(key).map(|id| channel_source(id));
        std::iter::once(key.to_string()).chain(channel).collect()
    }

    pub(crate) fn learn_channel(&self, key: &str, channel_id: &str) {
        let mut channels = self.channels.lock();
        if channels.get(key).map(String::as_str) != Some(channel_id) {
            channels.insert(key.to_string(), channel_id.to_string());
        }
    }

    /// Writes the record of shown items now, on the calling thread. Call it when the app exits.
    pub fn flush_seen(&self) {
        if let Some((version, value)) = self.take_seen_snapshot() {
            self.write_seen(version, &value);
        }
    }

    // ---- clocks

    /// Local wall-clock time, ms.
    pub(crate) fn now(&self) -> u64 {
        self.svc.clock.now_ms()
    }

    /// YouTube's time now, ms.
    pub(crate) fn yt_now(&self) -> i64 {
        self.to_yt(self.now())
    }

    /// A local time on YouTube's clock.
    pub(crate) fn to_yt(&self, local: u64) -> i64 {
        local as i64 + self.skew.load(Ordering::Relaxed)
    }

    // ---- requests

    /// Calls an InnerTube endpoint as the YouTube web client does.
    pub(crate) async fn innertube(&self, endpoint: &str, body: Value) -> Result<Value, Problem> {
        let (version, key) = {
            let c = self.client.lock();
            (c.version.clone(), c.key.clone())
        };
        let key = key.map(|k| format!("&key={k}")).unwrap_or_default();
        let url = format!("{YT}/youtubei/v1/{endpoint}?prettyPrint=false{key}");
        let (hl, accept_language) = youtube_language(i18n::lang());
        let mut payload = json!({
            "context": { "client": { "clientName": "WEB", "clientVersion": version, "hl": hl } }
        });
        if let (Some(p), Value::Object(extra)) = (payload.as_object_mut(), body) {
            p.extend(extra);
        }
        let req = Request::post_json(&url, &payload)
            .header("Accept-Language", accept_language)
            .header("Cookie", COOKIE)
            .header("Origin", YT)
            .timeout(INNERTUBE_TIMEOUT);
        let res = self.send(&url, req).await?;
        if let Some(date) = res.header("date").and_then(parse_http_date).filter(|d| *d != 0) {
            self.skew.store(date + 500 - self.now() as i64, Ordering::Relaxed);
        }
        if !res.ok() {
            return Err(Problem::Status(res.status));
        }
        serde_json::from_slice(&res.body).map_err(|e| Problem::Bad(format!("bad JSON from {endpoint}: {e}")))
    }

    /// Loads the chat page of a broadcast and learns the current client version and API key from it.
    pub(crate) async fn chat_page(&self, video_id: &str) -> Result<String, Problem> {
        let url = format!("{YT}/live_chat?v={video_id}&is_popout=1");
        let req = Request::get(&url)
            .header("Accept-Language", youtube_language(i18n::lang()).1)
            .header("Cookie", COOKIE)
            .timeout(CHAT_PAGE_TIMEOUT);
        let res = self.send(&url, req).await?;
        if !res.ok() {
            return Err(Problem::Status(res.status));
        }
        let html = res.text().into_owned();
        let mut c = self.client.lock();
        if let Some(key) = scrape_quoted(&html, "INNERTUBE_API_KEY") {
            c.key = Some(key);
        }
        if let Some(version) = scrape_quoted(&html, "INNERTUBE_CLIENT_VERSION") {
            c.version = version;
        }
        drop(c);
        Ok(html)
    }

    /// Sends a request and tells the route supervisor how it went.
    async fn send(&self, url: &str, req: Request) -> Result<Response, Problem> {
        let started = Instant::now();
        let res = self.svc.http.send(req).await;
        let took = started.elapsed();
        match res {
            Ok(r) => {
                self.svc.route.report(url, Ok(took));
                Ok(r)
            }
            Err(e) => {
                self.svc.route.report(url, Err((&e, took)));
                Err(Problem::Net(e))
            }
        }
    }

    /// What the player knows about a video.
    pub(crate) async fn video_info(&self, video_id: &str) -> Result<VideoInfo, Problem> {
        let p = self.innertube("player", json!({ "videoId": video_id })).await?;
        let d = |k: &str| at(&p, &["videoDetails", k]);
        let live_now = at(&p, &["microformat", "playerMicroformatRenderer", "liveBroadcastDetails", "isLiveNow"]);
        let channel_id = truthy_text(d("channelId"));
        // "ERROR" is a video that does not exist; every other status but "OK" is a refusal.
        let status = truthy_text(at(&p, &["playabilityStatus", "status"])).filter(|s| s != "OK" && s != "ERROR");
        let refusal = status
            .filter(|_| channel_id.is_none())
            .map(|s| truthy_text(at(&p, &["playabilityStatus", "reason"])).unwrap_or(s));
        Ok(VideoInfo {
            title: truthy_text(d("title")).unwrap_or_default(),
            author: truthy_text(d("author")).unwrap_or_default(),
            channel_id,
            refusal,
            live: truthy(d("isLive")) || truthy(live_now),
            upcoming: truthy(d("isUpcoming")),
            stream: truthy(d("isLiveContent")),
        })
    }

    // ---- who reads what

    /// Registers a chat reader for `video`; returns its token.
    pub(crate) fn start_reading(&self, video: &str) -> u64 {
        let token = self.tokens.fetch_add(1, Ordering::Relaxed);
        self.reading.lock().insert(video.to_string(), token);
        self.reading_changed.notify_waiters();
        token
    }

    /// Unregisters the reader with `token` (a newer reader of the same video stays).
    pub(crate) fn stop_reading(&self, video: &str, token: u64) {
        let mut r = self.reading.lock();
        if r.get(video) == Some(&token) {
            r.remove(video);
            drop(r);
            self.reading_changed.notify_waiters();
        }
    }

    pub(crate) fn is_reading(&self, video: &str) -> bool {
        self.reading.lock().contains_key(video)
    }

    fn reading_set(&self) -> HashSet<String> {
        self.reading.lock().keys().cloned().collect()
    }

    // ---- the record of shown items

    /// Runs `f` on the record of `video` (if any).
    pub(crate) fn seen_entry<T>(&self, video: &str, f: impl FnOnce(Option<&crate::seen::Entry>) -> T) -> T {
        f(self.seen.lock().book.get(video))
    }

    /// An item of `video` was handled. It is written to disk within 2 seconds, even if a lazier
    /// save was already planned: after a hard exit it must not be shown (or executed) twice.
    pub(crate) fn mark_seen(&self, video: &str, ts: i64, id: &str) {
        let reading = self.reading_set();
        let now = self.now();
        let mut s = self.seen.lock();
        s.book.mark(video, ts, id, now, &reading);
        s.dirty = true;
        if !s.soon {
            if let Some(t) = s.timer.take() {
                t.abort();
            }
            s.timer = Some(self.save_after(SEEN_SAVE_SOON));
            s.soon = true;
        }
    }

    /// The chat of `video` answered: its history stays worth keeping after a quick restart.
    pub(crate) fn touch_seen(&self, video: &str) {
        let reading = self.reading_set();
        let now = self.now();
        let mut s = self.seen.lock();
        s.book.touch(video, now, &reading);
        s.dirty = true;
        if s.timer.is_none() {
            s.timer = Some(self.save_after(SEEN_SAVE_LATER));
        }
    }

    /// Saves now, off the runtime threads.
    pub(crate) fn save_seen_now(&self) {
        let Some((version, value)) = self.take_seen_snapshot() else { return };
        let Some(me) = self.me.upgrade() else { return };
        drop(self.svc.rt.spawn_blocking(move || me.write_seen(version, &value)));
    }

    fn save_after(&self, delay: Duration) -> AbortHandle {
        let me = self.me.clone();
        self.svc
            .rt
            .spawn(async move {
                tokio::time::sleep(delay).await;
                if let Some(me) = me.upgrade() {
                    me.save_seen_now();
                }
            })
            .abort_handle()
    }

    /// Clears the pending save and returns what to write, if anything changed.
    fn take_seen_snapshot(&self) -> Option<(u64, Value)> {
        let mut s = self.seen.lock();
        if let Some(t) = s.timer.take() {
            t.abort();
        }
        s.soon = false;
        if !s.dirty {
            return None;
        }
        s.dirty = false;
        let version = self.seen_version.fetch_add(1, Ordering::Relaxed) + 1;
        Some((version, s.book.to_json()))
    }

    fn write_seen(&self, version: u64, value: &Value) {
        let mut written = self.seen_written.lock();
        if *written > version {
            return;
        }
        *written = version;
        self.svc.store.save(SEEN_STORE, value);
    }
}

/// [`streamchat_core::Message::source`] of the messages of a channel.
pub(crate) fn channel_source(channel_id: &str) -> String {
    format!("youtube:{channel_id}")
}

/// A one-way "stop" signal that any number of tasks can wait for.
#[derive(Clone)]
pub(crate) struct Cancel(Arc<watch::Sender<bool>>);

impl Cancel {
    pub fn new() -> Cancel {
        Cancel(Arc::new(watch::channel(false).0))
    }

    pub fn cancel(&self) {
        self.0.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }

    /// Resolves once [`Cancel::cancel`] was called (at once if it already was).
    pub async fn cancelled(&self) {
        let mut rx = self.0.subscribe();
        let _ = rx.wait_for(|c| *c).await;
    }
}

impl YouTube {
    /// Waits out a back-off: `delay`, or less if the route to YouTube changed meanwhile (the old
    /// route's connections are gone, so there is no point in waiting).
    pub(crate) async fn nap(&self, delay: Duration) {
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = self.svc.route.changed() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn youtube_is_asked_in_the_language_of_the_plugin() {
        assert_eq!(youtube_language(Lang::En), ("en", "en-US,en;q=0.9"));
        assert_eq!(youtube_language(Lang::Ru), ("ru", "ru-RU,ru;q=0.9,en;q=0.8"));
    }
}
