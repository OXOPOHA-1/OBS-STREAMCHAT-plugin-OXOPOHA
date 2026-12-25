//! The hub: takes messages from every connector and fans them out to the connected pages
//! (overlays in OBS, docks, the settings page) as named events. How an event travels to a page is
//! the web server's business; a renderer inside the process reads the same [`Frame`]s directly.
//!
//! It also owns the short-lived chat state that pages need when they (re)connect: recent history,
//! moderator deletions, "remove from stream" marks and the featured ("show on screen") message.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use parking_lot::{Mutex, MutexGuard, RwLock};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::mpsc;

use crate::clock::Clock;
use crate::model::{Message, Platform, Reason, ReasonKind, Selector, Status};

/// Messages kept for lookups. More than a dock keeps on screen, so everything visible there can
/// still be shown on stream, hidden or found by a moderator command.
const HISTORY_SIZE: usize = 1000;
/// How many of them a connecting page gets.
const INIT_HISTORY: usize = 200;
/// Mentions, donations, subscriptions and raids kept longer than the rest: what a streamer looks
/// for after a reload, however fast the chat was meanwhile.
const KEPT_SIZE: usize = 60;
const MODLOG_SIZE: usize = 50;
const SEEN_SIZE: usize = 2000;
/// Messages removed by moderators, kept so docks can show them struck through with the reason.
const DELETED_SIZE: usize = 200;
/// Test messages are not history, but "show on screen" must still find them.
const TESTS_SIZE: usize = 30;
/// Length limit of the "show on screen" queue.
pub const FEATURE_QUEUE_MAX: usize = 20;
/// A page that stopped reading (sleeping tab, frozen source) is cut off once this much is queued
/// for it; the browser reconnects and gets a fresh history instead of an endless backlog.
const CLIENT_BACKLOG_LIMIT: usize = 1_000_000;

/// One event, serialized once and shared between all recipients: cloning it is cheap.
#[derive(Clone, Debug)]
pub struct Frame(Arc<FrameData>);

#[derive(Debug)]
struct FrameData {
    event: String,
    json: String,
}

impl Frame {
    fn new(event: &str, data: &impl Serialize) -> Frame {
        let json = serde_json::to_string(data).unwrap_or_else(|_| "null".into());
        Frame(Arc::new(FrameData { event: event.to_string(), json }))
    }

    /// The name of the event: `init`, `msg`, `del`, ...
    pub fn event(&self) -> &str {
        &self.0.event
    }

    /// Its data: one JSON value on one line.
    pub fn json(&self) -> &str {
        &self.0.json
    }

    /// What it counts for against the backlog limit.
    fn size(&self) -> usize {
        self.0.event.len() + self.0.json.len()
    }
}

fn frame(event: &str, data: &impl Serialize) -> Frame {
    Frame::new(event, data)
}

/// What kind of page is listening.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientKind {
    /// The chat as viewers see it (an OBS source).
    Overlay,
    /// An overlay whose look is fixed in its URL.
    Fixed,
    /// A preview of the overlay inside the settings page.
    Preview,
    /// The streamer's own chat.
    Dock,
    /// The settings page.
    Panel,
    /// Anything that did not say what it is.
    Legacy,
}

impl ClientKind {
    pub const ALL: [ClientKind; 6] = [
        ClientKind::Overlay,
        ClientKind::Fixed,
        ClientKind::Preview,
        ClientKind::Dock,
        ClientKind::Panel,
        ClientKind::Legacy,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ClientKind::Overlay => "overlay",
            ClientKind::Fixed => "fixed",
            ClientKind::Preview => "preview",
            ClientKind::Dock => "dock",
            ClientKind::Panel => "panel",
            ClientKind::Legacy => "legacy",
        }
    }

    pub fn parse(s: &str) -> ClientKind {
        ClientKind::ALL.into_iter().find(|k| k.as_str() == s).unwrap_or(ClientKind::Legacy)
    }

    /// Pages that show what goes on stream: hidden messages never reach them.
    pub fn on_stream(self) -> bool {
        !matches!(self, ClientKind::Dock | ClientKind::Panel)
    }
}

/// How a page introduces itself when it opens the event stream.
#[derive(Clone, Debug)]
pub struct ClientInfo {
    pub kind: ClientKind,
    /// Page id chosen by the page (stable across its reloads).
    pub pid: Option<String>,
    /// Which look this overlay uses (an OBS source id); `None` = the default look.
    pub view: Option<String>,
    pub history: bool,
    pub user_agent: String,
}

impl Default for ClientInfo {
    fn default() -> Self {
        ClientInfo { kind: ClientKind::Legacy, pid: None, view: None, history: true, user_agent: String::new() }
    }
}

struct Client {
    id: u64,
    kind: ClientKind,
    pid: Option<String>,
    view: Option<String>,
    ua: String,
    since: u64,
    tx: mpsc::UnboundedSender<Frame>,
    queued: Arc<AtomicUsize>,
}

/// A page's event stream. Dropping it disconnects the page.
pub struct Subscription {
    id: u64,
    hub: Weak<Hub>,
    rx: mpsc::UnboundedReceiver<Frame>,
    queued: Arc<AtomicUsize>,
}

impl Subscription {
    /// The next frame, or `None` when the hub cut this page off.
    pub async fn recv(&mut self) -> Option<Frame> {
        let f = self.rx.recv().await?;
        self.settle(&f);
        Some(f)
    }

    /// Non-blocking variant of [`Subscription::recv`], for readers with a loop of their own.
    pub fn try_recv(&mut self) -> Option<Frame> {
        let f = self.rx.try_recv().ok()?;
        self.settle(&f);
        Some(f)
    }

    fn settle(&self, f: &Frame) {
        // Saturating: the init frame is deliberately not counted against the backlog limit.
        let mut q = self.queued.load(Ordering::Acquire);
        while let Err(now) =
            self.queued.compare_exchange_weak(q, q.saturating_sub(f.size()), Ordering::AcqRel, Ordering::Acquire)
        {
            q = now;
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(hub) = self.hub.upgrade() {
            hub.remove_client(self.id);
        }
    }
}

/// How many pages of each kind are connected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub overlay: u32,
    pub fixed: u32,
    pub preview: u32,
    pub dock: u32,
    pub panel: u32,
    pub legacy: u32,
}

impl Counts {
    /// Pages that put the chat on stream.
    pub fn on_stream(&self) -> u32 {
        self.overlay + self.fixed
    }
}

/// A connected page, for diagnostics.
#[derive(Clone, Debug, Serialize)]
pub struct ClientReport {
    pub kind: &'static str,
    pub pid: Option<String>,
    pub view: Option<String>,
    pub ua: String,
    pub since: u64,
}

/// Whom "remove from stream" applies to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HideSel {
    /// One message.
    Id(String),
    /// Everything from one person, until the program closes (`forever` is persisted by the caller).
    User { platform: Platform, user_id: Option<String>, name: Option<String>, forever: bool },
}

fn low(s: &str) -> String {
    s.trim().to_lowercase().trim_start_matches('@').to_string()
}

impl HideSel {
    /// Reads a selector from untrusted JSON: `{id}` or `{platform, userId?, name?, scope?}`.
    pub fn from_json(v: &Value) -> Option<HideSel> {
        let s = |key: &str, max: usize| -> Option<String> {
            let raw = match v.get(key)? {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                _ => return None,
            };
            (!raw.is_empty()).then(|| raw.chars().take(max).collect())
        };
        if let Some(id) = s("id", 200) {
            return Some(HideSel::Id(id));
        }
        let platform = Platform::parse(v.get("platform")?.as_str()?)?;
        let (user_id, name) = (s("userId", 120), s("name", 100));
        if user_id.is_none() && name.is_none() {
            return None;
        }
        let forever = v.get("scope").and_then(Value::as_str) == Some("forever");
        Some(HideSel::User { platform, user_id, name, forever })
    }

    fn matches(&self, m: &Message) -> bool {
        match self {
            HideSel::Id(id) => m.id == *id,
            HideSel::User { platform, user_id, name, .. } => {
                if m.platform != *platform {
                    return false;
                }
                match user_id {
                    Some(uid) => m.user.id.as_deref() == Some(uid.as_str()),
                    None => name.as_deref().is_some_and(|n| low(&m.user.name) == low(n)),
                }
            }
        }
    }

    /// Mute keys: by user id (names change) and by name.
    fn mute_keys(&self) -> Vec<String> {
        match self {
            HideSel::Id(_) => vec![],
            HideSel::User { platform, user_id, name, .. } => {
                let mut k = Vec::with_capacity(2);
                if let Some(id) = user_id {
                    k.push(format!("{platform}:{id}"));
                }
                if let Some(n) = name {
                    k.push(format!("{platform}:@{}", low(n)));
                }
                k
            }
        }
    }

    fn to_json(&self, hidden: bool) -> Value {
        match self {
            HideSel::Id(id) => json!({ "id": id, "hidden": hidden }),
            HideSel::User { platform, user_id, name, forever } => {
                let mut o = json!({ "platform": platform, "scope": if *forever { "forever" } else { "session" }, "hidden": hidden });
                if let Some(id) = user_id {
                    o["userId"] = json!(id);
                }
                if let Some(n) = name {
                    o["name"] = json!(n);
                }
                o
            }
        }
    }
}

fn msg_mute_keys(m: &Message) -> [Option<String>; 2] {
    [
        m.user.id.as_ref().filter(|id| !id.is_empty()).map(|id| format!("{}:{id}", m.platform)),
        (!m.user.name.is_empty()).then(|| format!("{}:@{}", m.platform, low(&m.user.name))),
    ]
}

/// The result of a hide/unhide: the event that was broadcast plus how many messages it touched.
#[derive(Clone, Debug)]
pub struct HideOutcome {
    pub event: Value,
    pub count: usize,
}

/// State of "show on screen".
#[derive(Clone, Debug, Serialize)]
pub struct FeatureState {
    pub current: Option<Message>,
    /// How many messages wait in the queue.
    pub queue: usize,
    /// When the current one goes away (ms), `0` = when the streamer removes it.
    pub until: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeatureError {
    /// No such message in recent history.
    NotFound,
    QueueFull,
}

/// A line of the moderator-command journal.
#[derive(Clone, Debug, Serialize)]
pub struct ModlogEntry {
    pub at: u64,
    pub platform: Platform,
    pub user: String,
    pub ok: bool,
    pub text: String,
}

struct Deleted {
    reason: Reason,
    msg: Message,
}

/// Recently seen ids, oldest forgotten first.
#[derive(Default)]
struct Seen {
    set: HashSet<String>,
    order: VecDeque<String>,
}

impl Seen {
    /// `true` if the id is new.
    fn insert(&mut self, id: &str) -> bool {
        if !self.set.insert(id.to_string()) {
            return false;
        }
        self.order.push_back(id.to_string());
        if self.order.len() > SEEN_SIZE
            && let Some(old) = self.order.pop_front()
        {
            self.set.remove(&old);
        }
        true
    }
}

#[derive(Default)]
struct Featured {
    current: Option<Message>,
    /// Waiting messages, each with its own time on screen (`None`: the configured one). Copies:
    /// a busy chat pushes a message out of the history long before its turn comes.
    queue: VecDeque<(Message, Option<u32>)>,
    until: u64,
    /// Bumped on every change, so an expired timer of an older message does nothing.
    generation: u64,
}

struct Inner {
    history: VecDeque<Message>,
    /// The messages worth keeping that have left the history, oldest first.
    kept: VecDeque<Message>,
    is_mention: Option<MentionTest>,
    deleted: VecDeque<Deleted>,
    tests: VecDeque<Message>,
    seen: Seen,
    muted: HashSet<String>,
    statuses: Vec<Status>,
    clients: Vec<Client>,
    next_client: u64,
    settings: Arc<Value>,
    views: HashMap<String, Arc<Value>>,
    filters: Arc<Value>,
    journal: VecDeque<ModlogEntry>,
    build: String,
    me: Vec<String>,
    me_sent: Vec<String>,
    featured: Featured,
    featured_secs: u32,
    /// Extra top-level keys of `init`, owned by the application (app info, accounts, styles…).
    extras: serde_json::Map<String, Value>,
}

/// Brings a view with [`Hub::set_view`] if there is such a one. Runs outside of the hub lock.
type ViewMaker = Arc<dyn Fn(&str) + Send + Sync>;
type PushHook = Arc<dyn Fn(&mut Message) + Send + Sync>;
type StoredHook = Arc<dyn Fn(&Message) + Send + Sync>;
/// Tells whether a message mentions the streamer. Runs under the hub lock: it must not call back.
pub type MentionTest = Box<dyn Fn(&Message) -> bool + Send>;
/// Makes a test from the `filters` settings and the streamer's names (`None`: mentions are off).
type MentionTests = Arc<dyn Fn(&Value, &[String]) -> Option<MentionTest> + Send + Sync>;

pub struct Hub {
    inner: Mutex<Inner>,
    hooks: RwLock<Vec<PushHook>>,
    stored_hooks: RwLock<Vec<StoredHook>>,
    mention_tests: RwLock<Option<MentionTests>>,
    view_maker: RwLock<Option<ViewMaker>>,
    clock: Arc<dyn Clock>,
    rt: Handle,
    me: Weak<Hub>,
}

impl Hub {
    /// Creates the hub; its timers run on `rt`.
    pub fn new(rt: Handle, clock: Arc<dyn Clock>) -> Arc<Hub> {
        Arc::new_cyclic(|me| Hub {
            inner: Mutex::new(Inner {
                history: VecDeque::with_capacity(HISTORY_SIZE + 1),
                kept: VecDeque::new(),
                is_mention: None,
                deleted: VecDeque::new(),
                tests: VecDeque::new(),
                seen: Seen::default(),
                muted: HashSet::new(),
                statuses: Vec::new(),
                clients: Vec::new(),
                next_client: 1,
                settings: Arc::new(json!({})),
                views: HashMap::new(),
                filters: Arc::new(json!({})),
                journal: VecDeque::new(),
                build: String::new(),
                me: Vec::new(),
                me_sent: Vec::new(),
                featured: Featured::default(),
                featured_secs: 15,
                extras: serde_json::Map::new(),
            }),
            hooks: RwLock::new(Vec::new()),
            stored_hooks: RwLock::new(Vec::new()),
            mention_tests: RwLock::new(None),
            view_maker: RwLock::new(None),
            clock,
            rt,
            me: me.clone(),
        })
    }

    pub fn now(&self) -> u64 {
        self.clock.now_ms()
    }

    /// Registers a check that sees every real message before it is stored and sent (moderator
    /// commands, anti-spam, image prefetch). Hooks run outside the hub lock and must be quick.
    pub fn add_push_hook(&self, hook: impl Fn(&mut Message) + Send + Sync + 'static) {
        self.hooks.write().push(Arc::new(hook));
    }

    /// Registers a reaction to every real message once it is stored and sent (so it can already be
    /// featured or found). Runs outside the hub lock; it may call back into the hub.
    pub fn add_stored_hook(&self, hook: impl Fn(&Message) + Send + Sync + 'static) {
        self.stored_hooks.write().push(Arc::new(hook));
    }

    /// How to recognize a mention, so that mentions can be kept longer than other messages. Asked
    /// for a new test whenever the filters or the streamer's names change.
    pub fn set_mention_tests(&self, make: impl Fn(&Value, &[String]) -> Option<MentionTest> + Send + Sync + 'static) {
        *self.mention_tests.write() = Some(Arc::new(make));
        self.renew_mention_test(&mut self.inner.lock());
    }

    fn renew_mention_test(&self, g: &mut Inner) {
        let make = self.mention_tests.read().clone();
        g.is_mention = make.and_then(|make| make(&g.filters, &g.me_now()));
    }

    // ---- messages

    /// Takes a message from a connector. Duplicates (the same channel configured twice) are dropped.
    pub fn push(&self, mut msg: Message) {
        if msg.ts == 0 {
            msg.ts = self.now();
        }
        if msg.test {
            let f = frame("msg", &msg);
            let mut g = self.inner.lock();
            if !msg.id.is_empty() {
                g.tests.push_back(msg);
                if g.tests.len() > TESTS_SIZE {
                    g.tests.pop_front();
                }
            }
            g.write(&f, |_| true);
            return;
        }
        {
            let mut g = self.inner.lock();
            if !msg.id.is_empty() && !g.seen.insert(&msg.id) {
                return;
            }
            if !g.muted.is_empty() && msg_mute_keys(&msg).iter().flatten().any(|k| g.muted.contains(k)) {
                msg.hidden = true;
            }
        }
        let hooks: Vec<PushHook> = self.hooks.read().clone();
        for h in &hooks {
            h(&mut msg);
        }
        let f = frame("msg", &msg);
        let hidden = msg.hidden;
        let stored: Vec<StoredHook> = self.stored_hooks.read().clone();
        let copy = (!stored.is_empty()).then(|| msg.clone());
        {
            let mut g = self.inner.lock();
            g.history.push_back(msg);
            if g.history.len() > HISTORY_SIZE
                && let Some(old) = g.history.pop_front()
                && g.worth_keeping(&old)
            {
                g.kept.push_back(old);
                thin_out(&mut g.kept, |m| m);
            }
            // Hidden messages are not sent to the stream at all.
            g.write(&f, |c| !hidden || !c.kind.on_stream());
        }
        if let Some(msg) = copy {
            for h in &stored {
                h(&msg);
            }
        }
    }

    /// An example for previews only: not stored, not shown on stream or in docks.
    /// `pid` limits it to one preview.
    pub fn push_preview(&self, mut msg: Message, pid: Option<&str>) {
        if msg.ts == 0 {
            msg.ts = self.now();
        }
        let f = frame("msg", &msg);
        self.inner.lock().write(&f, |c| is_preview(c, pid));
    }

    pub fn preview_count(&self, pid: Option<&str>) -> usize {
        self.inner.lock().clients.iter().filter(|c| is_preview(c, pid)).count()
    }

    /// A service event for every page (for example "image ready").
    pub fn notify(&self, event: &str, data: &impl Serialize) {
        let f = frame(event, data);
        self.inner.lock().write(&f, |_| true);
    }

    /// A moderator removed a message or everything a user wrote.
    pub fn remove(&self, sel: &Selector, reason: Reason) {
        let mut g = self.inner.lock();
        let now = self.now();
        let gone = g.take(|m| sel.matches(m));
        // Deleted first and banned later: docks should say "ban", not "deleted".
        if !matches!(sel, Selector::Id { .. }) && reason.kind != ReasonKind::Deleted {
            for d in g.deleted.iter_mut().filter(|d| sel.matches(&d.msg)) {
                d.reason = reason;
            }
        }
        g.bury(gone, reason);
        let mut ev = serde_json::to_value(sel).unwrap_or_default();
        ev["reason"] = json!(reason);
        g.write(&frame("del", &ev), |_| true);
        self.unfeature(&mut g, now, |m| sel.matches(m));
    }

    /// A moderator cleared a channel's chat.
    pub fn clear(&self, platform: Platform, channel: &str) {
        let mut g = self.inner.lock();
        let now = self.now();
        let gone = g.take(|m| m.platform == platform && m.channel == channel);
        g.bury(gone, Reason::CLEAR);
        g.write(&frame("clear", &json!({ "platform": platform, "channel": channel, "reason": Reason::CLEAR })), |_| {
            true
        });
        self.unfeature(&mut g, now, |m| m.platform == platform && m.channel == channel);
    }

    /// The streamer's "Clear chat": removes everything everywhere, history included, so a reloaded
    /// source does not bring old messages back.
    pub fn clear_all(&self) {
        let mut g = self.inner.lock();
        let now = self.now();
        g.history.clear();
        g.kept.clear();
        g.deleted.clear();
        g.tests.clear();
        g.write(&frame("clear-all", &json!({ "at": now })), |_| true);
        if g.featured.current.is_some() || !g.featured.queue.is_empty() {
            g.featured.queue.clear();
            self.show(&mut g, now, None, None);
        }
    }

    // ---- remove from stream (not a platform ban: the message just is not shown to viewers)

    pub fn hide(&self, sel: &HideSel) -> HideOutcome {
        self.set_hidden(sel, true)
    }

    pub fn unhide(&self, sel: &HideSel) -> HideOutcome {
        self.set_hidden(sel, false)
    }

    fn set_hidden(&self, sel: &HideSel, hidden: bool) -> HideOutcome {
        let mut guard = self.inner.lock();
        let g = &mut *guard;
        let now = self.now();
        let keys = sel.mute_keys();
        if hidden {
            // By user id when known (names change), otherwise by name.
            if let Some(k) = keys.first() {
                g.muted.insert(k.clone());
            }
        } else {
            for k in &keys {
                g.muted.remove(k);
            }
        }
        let mut count = 0;
        let mut also_unmute = Vec::new();
        for m in g.kept.iter_mut().chain(&mut g.history).filter(|m| sel.matches(m)) {
            count += 1;
            m.hidden = hidden;
            if !hidden && !matches!(sel, HideSel::Id(_)) {
                also_unmute.extend(msg_mute_keys(m).into_iter().flatten());
            }
        }
        for k in also_unmute {
            g.muted.remove(&k);
        }
        let event = sel.to_json(hidden);
        g.write(&frame("hide", &event), |_| true);
        if hidden {
            self.unfeature(g, now, |m| sel.matches(m));
        }
        HideOutcome { event, count }
    }

    /// Whether a person is hidden until the program closes.
    pub fn is_muted(&self, sel: &HideSel) -> bool {
        let g = self.inner.lock();
        sel.mute_keys().iter().any(|k| g.muted.contains(k))
    }

    // ---- show on screen

    pub fn feature_state(&self) -> FeatureState {
        self.inner.lock().feature_state()
    }

    /// Seconds a featured message stays on screen; `0` = until removed.
    pub fn set_featured_secs(&self, secs: u32) {
        self.inner.lock().featured_secs = secs;
    }

    /// Shows a message large on stream. With `queue`, it waits for the current one to finish.
    /// Returns the new state and whether the message was queued rather than shown.
    pub fn feature(&self, id: &str, queue: bool) -> Result<(FeatureState, bool), FeatureError> {
        self.feature_for(id, queue, None)
    }

    /// Like `feature`, with this message's own time on screen in seconds (`Some(0)`: until it is
    /// removed; `None`: the configured time).
    pub fn feature_for(&self, id: &str, queue: bool, secs: Option<u32>) -> Result<(FeatureState, bool), FeatureError> {
        let mut g = self.inner.lock();
        let now = self.now();
        let m = g.find(id).cloned().ok_or(FeatureError::NotFound)?;
        if queue && g.featured.current.is_some() {
            let already = g.featured.current.as_ref().is_some_and(|c| c.id == id)
                || g.featured.queue.iter().any(|(q, _)| q.id == id);
            if !already {
                if g.featured.queue.len() >= FEATURE_QUEUE_MAX {
                    return Err(FeatureError::QueueFull);
                }
                g.featured.queue.push_back((m, secs));
            }
            g.send_feature();
            return Ok((g.feature_state(), true));
        }
        g.featured.queue.retain(|(q, _)| q.id != id);
        self.show(&mut g, now, Some(m), secs);
        Ok((g.feature_state(), false))
    }

    /// The next queued message, or nothing on screen if the queue is empty.
    pub fn feature_next(&self) {
        let mut g = self.inner.lock();
        let now = self.now();
        self.next(&mut g, now);
    }

    /// Removes the featured message and empties the queue.
    pub fn feature_clear(&self) {
        let mut g = self.inner.lock();
        let now = self.now();
        g.featured.queue.clear();
        self.show(&mut g, now, None, None);
    }

    fn next(&self, g: &mut Inner, now: u64) {
        match g.featured.queue.pop_front() {
            Some((m, secs)) => self.show(g, now, Some(m), secs),
            None => self.show(g, now, None, None),
        }
    }

    fn show(&self, g: &mut Inner, now: u64, msg: Option<Message>, secs: Option<u32>) {
        g.featured.generation += 1;
        let secs = secs.unwrap_or(g.featured_secs);
        match msg {
            Some(mut m) => {
                m.hidden = false;
                g.featured.current = Some(m);
                g.featured.until = if secs > 0 { now + u64::from(secs) * 1000 } else { 0 };
                if secs > 0 {
                    let (weak, generation) = (self.me.clone(), g.featured.generation);
                    self.rt.spawn(async move {
                        tokio::time::sleep(Duration::from_secs(u64::from(secs))).await;
                        if let Some(hub) = weak.upgrade() {
                            let mut g = hub.inner.lock();
                            if g.featured.generation == generation {
                                let now = hub.now();
                                hub.next(&mut g, now);
                            }
                        }
                    });
                }
            }
            None => {
                g.featured.current = None;
                g.featured.until = 0;
            }
        }
        g.send_feature();
    }

    /// Something shown (or queued) was deleted or hidden: take it off the screen.
    fn unfeature(&self, g: &mut Inner, now: u64, test: impl Fn(&Message) -> bool) {
        let before = g.featured.queue.len();
        g.featured.queue.retain(|(m, _)| !test(m));
        if g.featured.current.as_ref().is_some_and(&test) {
            self.next(g, now);
        } else if g.featured.queue.len() != before {
            g.send_feature();
        }
    }

    // ---- statuses

    pub fn set_status(&self, key: &str, mut st: Status) {
        st.key = key.to_string();
        st.updated = self.now();
        let mut g = self.inner.lock();
        let f = frame("status", &st);
        match g.statuses.iter_mut().find(|s| s.key == key) {
            Some(slot) => *slot = st,
            None => g.statuses.push(st),
        }
        g.write(&f, |_| true);
        // A YouTube channel title became known: mentions of it should be highlighted too.
        if key.starts_with("youtube:ch:") {
            self.me_check(&mut g);
        }
    }

    pub fn drop_status(&self, key: &str) {
        let mut g = self.inner.lock();
        let before = g.statuses.len();
        g.statuses.retain(|s| s.key != key);
        if g.statuses.len() == before {
            return;
        }
        g.write(&frame("status-drop", &json!({ "key": key })), |_| true);
        if key.starts_with("youtube:ch:") {
            self.me_check(&mut g);
        }
    }

    pub fn status(&self, key: &str) -> Option<Status> {
        self.inner.lock().statuses.iter().find(|s| s.key == key).cloned()
    }

    pub fn statuses(&self) -> Vec<Status> {
        self.inner.lock().statuses.clone()
    }

    /// Drops every status whose key starts with `prefix`.
    pub fn drop_statuses_with_prefix(&self, prefix: &str) {
        let keys: Vec<String> =
            self.inner.lock().statuses.iter().filter(|s| s.key.starts_with(prefix)).map(|s| s.key.clone()).collect();
        for k in keys {
            self.drop_status(&k);
        }
    }

    fn me_check(&self, g: &mut Inner) {
        let me = g.me_now();
        if me == g.me_sent {
            return;
        }
        g.me_sent = me.clone();
        g.write(&frame("me", &json!({ "me": me })), |_| true);
        self.renew_mention_test(g);
    }

    /// The streamer's own names from the settings, for highlighting mentions in docks.
    pub fn set_me(&self, names: Vec<String>) {
        let mut g = self.inner.lock();
        g.me = names;
        self.me_check(&mut g);
    }

    // ---- settings pushed to pages

    /// The default overlay look. `origin` is the id of the page that changed it (so it can ignore the echo).
    pub fn set_settings(&self, settings: Value, origin: Option<&str>) {
        let mut g = self.inner.lock();
        g.settings = Arc::new(settings);
        let f = frame("settings", &json!({ "settings": &*g.settings, "origin": origin }));
        g.write(&f, |c| c.view.is_none());
    }

    pub fn settings(&self) -> Arc<Value> {
        self.inner.lock().settings.clone()
    }

    /// The look of one OBS source. Only overlays opened with this `view` get it.
    pub fn set_view(&self, view: &str, settings: Value) {
        let mut g = self.inner.lock();
        let settings = Arc::new(settings);
        g.views.insert(view.to_string(), settings.clone());
        let f = frame("settings", &json!({ "settings": &*settings, "view": view }));
        g.write(&f, |c| c.view.as_deref() == Some(view));
    }

    /// Who brings a view that nobody has looked at yet: there are more of them than are worth keeping.
    pub fn make_views(&self, maker: impl Fn(&str) + Send + Sync + 'static) {
        *self.view_maker.write() = Some(Arc::new(maker));
    }

    /// The state of the hub, with this view in it if it can be had.
    fn with_view(&self, view: Option<&str>) -> MutexGuard<'_, Inner> {
        let maker = self.view_maker.read().clone();
        if let (Some(view), Some(maker)) = (view, maker) {
            // One that nobody looks at may be dropped again before this one does.
            for _ in 0..3 {
                let inner = self.inner.lock();
                if inner.views.contains_key(view) {
                    return inner;
                }
                drop(inner);
                maker(view);
            }
        }
        self.inner.lock()
    }

    pub fn drop_view(&self, view: &str) {
        self.inner.lock().views.remove(view);
    }

    pub fn set_filters(&self, filters: Value, origin: Option<&str>) {
        let mut g = self.inner.lock();
        g.filters = Arc::new(filters);
        self.renew_mention_test(&mut g);
        let f = frame("filters", &json!({ "filters": &*g.filters, "origin": origin }));
        g.write(&f, |_| true);
    }

    pub fn filters(&self) -> Arc<Value> {
        self.inner.lock().filters.clone()
    }

    /// Sets an extra top-level key of the `init` payload every page receives when it connects.
    /// Changing it does not notify connected pages: send an event for that.
    pub fn set_extra(&self, key: &str, value: Value) {
        self.inner.lock().extras.insert(key.to_string(), value);
    }

    /// The build id pages compare with their own to know when to reload themselves.
    pub fn set_build(&self, build: &str) {
        self.inner.lock().build = build.to_string();
    }

    pub fn modlog(&self, platform: Platform, user: &str, ok: bool, text: &str) -> ModlogEntry {
        let e = ModlogEntry { at: self.now(), platform, user: user.to_string(), ok, text: text.to_string() };
        let mut g = self.inner.lock();
        g.journal.push_back(e.clone());
        if g.journal.len() > MODLOG_SIZE {
            // Refusals go first: anybody in chat can cause one, the changes are what is looked for.
            let oldest = g.journal.iter().position(|e| !e.ok).unwrap_or(0);
            g.journal.remove(oldest);
        }
        g.write(&frame("modlog", &e), |_| true);
        e
    }

    // ---- pages

    pub fn counts(&self) -> Counts {
        self.inner.lock().counts()
    }

    pub fn clients(&self) -> Vec<ClientReport> {
        let g = self.inner.lock();
        g.clients
            .iter()
            .map(|c| ClientReport {
                kind: c.kind.as_str(),
                pid: c.pid.clone(),
                view: c.view.clone(),
                ua: c.ua.clone(),
                since: c.since,
            })
            .collect()
    }

    /// Recent history (oldest first), for moderation lookups and diagnostics.
    pub fn history(&self) -> Vec<Message> {
        self.inner.lock().history.iter().cloned().collect()
    }

    /// Finds a recent message by id.
    pub fn find(&self, id: &str) -> Option<Message> {
        self.inner.lock().find(id).cloned()
    }

    /// Connects a page. Its first frame is `init` with everything it needs to draw the current state.
    pub fn subscribe(&self, info: ClientInfo) -> Subscription {
        let view = info.view.map(|v| v.chars().take(64).collect::<String>()).filter(|v| !v.is_empty());
        let mut g = self.with_view(view.as_deref());
        let (tx, rx) = mpsc::unbounded_channel();
        let id = g.next_client;
        g.next_client += 1;
        let kind = info.kind;
        let pid = info.pid.map(|p| p.chars().take(64).collect::<String>()).filter(|p| !p.is_empty());

        let mut history: Vec<&Message> = Vec::new();
        if info.history {
            // Nothing hidden reaches the stream, even after the source reloads.
            history.extend(g.history.iter().rev().filter(|m| !(kind.on_stream() && m.hidden)).take(INIT_HISTORY));
            history.reverse();
            // Docks also show what moderators removed.
            if kind == ClientKind::Dock && !g.deleted.is_empty() {
                history.extend(g.deleted.iter().map(|d| &d.msg));
                history.sort_by_key(|m| m.ts);
            }
        }
        let settings = view.as_ref().and_then(|v| g.views.get(v)).unwrap_or(&g.settings).clone();
        let mut init = json!({
            "history": history,
            "statuses": g.statuses,
            "settings": &*settings,
            "counts": g.counts(),
            "filters": &*g.filters,
            "modlog": g.journal,
            "build": g.build,
            "me": g.me_now(),
            "featured": g.feature_state(),
        });
        for (k, v) in &g.extras {
            init[k.as_str()] = v.clone();
        }
        if kind == ClientKind::Dock {
            init["deleted"] = g.deleted.iter().map(|d| json!({ "id": d.msg.id, "reason": d.reason })).collect();
            if info.history {
                let earlier = g.history.len().saturating_sub(INIT_HISTORY);
                let in_history = g.history.iter().take(earlier).filter(|m| g.worth_keeping(m));
                let mut kept: VecDeque<&Message> = g.kept.iter().chain(in_history).collect();
                thin_out(&mut kept, |m| m);
                init["kept"] = json!(kept);
            }
        }
        // Not counted against the backlog: a history full of emotes is large by itself.
        let _ = tx.send(frame("init", &init));
        let queued = Arc::new(AtomicUsize::new(0));
        g.clients.push(Client {
            id,
            kind,
            pid,
            view,
            ua: info.user_agent.chars().take(300).collect(),
            since: self.now(),
            tx,
            queued: queued.clone(),
        });
        g.clients_changed();
        Subscription { id, hub: self.me.clone(), rx, queued }
    }

    fn remove_client(&self, id: u64) {
        let mut g = self.inner.lock();
        let before = g.clients.len();
        g.clients.retain(|c| c.id != id);
        if g.clients.len() != before {
            g.clients_changed();
        }
    }
}

fn is_preview(c: &Client, pid: Option<&str>) -> bool {
    c.kind == ClientKind::Preview && pid.is_none_or(|p| c.pid.as_deref() == Some(p))
}

impl Inner {
    /// Sends a frame to every page that passes `only`, cutting off pages that stopped reading.
    fn write(&mut self, f: &Frame, only: impl Fn(&Client) -> bool) {
        let mut cut = false;
        self.clients.retain(|c| {
            if !only(c) {
                return true;
            }
            if c.queued.load(Ordering::Acquire) > CLIENT_BACKLOG_LIMIT {
                cut = true;
                return false;
            }
            c.queued.fetch_add(f.size(), Ordering::AcqRel);
            c.tx.send(f.clone()).is_ok()
        });
        if cut {
            self.clients_changed();
        }
    }

    fn find(&self, id: &str) -> Option<&Message> {
        if id.is_empty() {
            return None;
        }
        [&self.history, &self.kept, &self.tests].into_iter().flatten().find(|m| m.id == id)
    }

    fn bury(&mut self, msgs: Vec<Message>, reason: Reason) {
        for msg in msgs.into_iter().filter(|m| !m.id.is_empty()) {
            self.deleted.push_back(Deleted { reason, msg });
        }
        while self.deleted.len() > DELETED_SIZE {
            self.deleted.pop_front();
        }
    }

    fn feature_state(&self) -> FeatureState {
        FeatureState {
            current: self.featured.current.clone(),
            queue: self.featured.queue.len(),
            until: self.featured.until,
        }
    }

    fn send_feature(&mut self) {
        let f = frame("feature", &self.feature_state());
        self.write(&f, |_| true);
    }

    fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for cl in &self.clients {
            match cl.kind {
                ClientKind::Overlay => c.overlay += 1,
                ClientKind::Fixed => c.fixed += 1,
                ClientKind::Preview => c.preview += 1,
                ClientKind::Dock => c.dock += 1,
                ClientKind::Panel => c.panel += 1,
                ClientKind::Legacy => c.legacy += 1,
            }
        }
        c
    }

    fn clients_changed(&mut self) {
        let f = frame("clients", &self.counts());
        self.write(&f, |_| true);
    }

    /// The streamer's names: from the settings plus YouTube channel titles once they are known
    /// (viewers write the title, the settings hold the @handle).
    fn me_now(&self) -> Vec<String> {
        let mut out = self.me.clone();
        let mut seen: HashSet<String> = out.iter().map(|s| s.to_lowercase()).collect();
        for s in self.statuses.iter().filter(|s| s.key.starts_with("youtube:ch:")) {
            let v: String = s.channel.trim().trim_start_matches('@').chars().take(100).collect();
            let is_channel_id = v.len() == 24
                && v.starts_with("UC")
                && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if v.is_empty()
                || is_channel_id
                || v.to_lowercase().starts_with("youtu.be/")
                || !seen.insert(v.to_lowercase())
            {
                continue;
            }
            out.push(v);
        }
        out
    }

    fn worth_keeping(&self, m: &Message) -> bool {
        // A flood of mentions must not push out what a person wrote once.
        m.spam.is_none() && (is_big_event(m) || self.is_mention.as_ref().is_some_and(|test| test(m)))
    }

    /// Takes messages out of everything a page could still get.
    fn take(&mut self, which: impl Fn(&Message) -> bool) -> Vec<Message> {
        let mut gone = Vec::new();
        for list in [&mut self.kept, &mut self.history] {
            list.retain(|m| {
                let stays = !which(m);
                if !stays {
                    gone.push(m.clone());
                }
                stays
            });
        }
        gone
    }
}

/// Donations, subscriptions and raids. Rewards and announcements can come by the dozen.
fn is_big_event(m: &Message) -> bool {
    m.event.as_ref().is_some_and(|e| matches!(e.kind.as_str(), "superchat" | "member" | "bits" | "sub" | "raid"))
}

/// Cuts a list of kept messages to its size. The oldest of the more numerous kind goes first, so
/// neither a gift-sub storm nor a popular name pushes out the other kind.
fn thin_out<T>(kept: &mut VecDeque<T>, message: impl Fn(&T) -> &Message) {
    while kept.len() > KEPT_SIZE {
        let events = kept.iter().filter(|m| is_big_event(message(m))).count();
        let from_events = events * 2 > kept.len();
        let oldest = kept.iter().position(|m| is_big_event(message(m)) == from_events).unwrap_or(0);
        kept.remove(oldest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;
    use crate::model::{Part, State, User};

    fn msg(id: &str, user_id: &str, name: &str) -> Message {
        Message::new(
            id,
            Platform::Twitch,
            "chan",
            User { id: Some(user_id.into()), name: name.into(), color: "#fff".into(), badges: vec![], avatar: None },
            vec![Part::text("hello")],
        )
    }

    /// Every frame queued for a page so far, as (event, data) pairs.
    fn drain(sub: &mut Subscription) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        while let Some(f) = sub.try_recv() {
            out.push((f.event().to_string(), serde_json::from_str(f.json()).unwrap()));
        }
        out
    }

    fn events(sub: &mut Subscription, name: &str) -> Vec<Value> {
        drain(sub).into_iter().filter(|(e, _)| e == name).map(|(_, d)| d).collect()
    }

    fn client(kind: ClientKind) -> ClientInfo {
        ClientInfo { kind, pid: Some("p1".into()), ..Default::default() }
    }

    fn hub() -> (Arc<Hub>, Arc<ManualClock>) {
        let clock = ManualClock::new(1_000_000);
        (Hub::new(Handle::current(), clock.clone()), clock)
    }

    #[tokio::test]
    async fn init_carries_history_and_duplicates_are_dropped() {
        let (hub, _) = hub();
        hub.push(msg("tw:1", "u1", "Ann"));
        hub.push(msg("tw:1", "u1", "Ann"));
        hub.push(msg("tw:2", "u2", "Bob"));
        let mut sub = hub.subscribe(client(ClientKind::Overlay));
        let all = drain(&mut sub);
        assert_eq!(all[0].0, "init");
        let ids: Vec<&str> =
            all[0].1["history"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["tw:1", "tw:2"]);
        assert_eq!(all[0].1["history"][0]["ts"], 1_000_000);
        assert_eq!(all[1].0, "clients");
        assert_eq!(all[1].1["overlay"], 1);
    }

    #[tokio::test]
    async fn hidden_messages_never_reach_the_stream() {
        let (hub, _) = hub();
        let mut overlay = hub.subscribe(client(ClientKind::Overlay));
        let mut dock = hub.subscribe(client(ClientKind::Dock));
        hub.push(msg("tw:1", "u1", "Ann"));
        let sel = HideSel::from_json(&json!({ "platform": "twitch", "userId": "u1", "name": "Ann" })).unwrap();
        let out = hub.hide(&sel);
        assert_eq!(out.count, 1);
        assert!(hub.is_muted(&sel));
        hub.push(msg("tw:2", "u1", "Ann"));
        hub.push(msg("tw:3", "u2", "Bob"));

        let seen: Vec<String> =
            events(&mut overlay, "msg").iter().map(|m| m["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(seen, ["tw:1", "tw:3"]);
        let dock_msgs = events(&mut dock, "msg");
        assert_eq!(dock_msgs.len(), 3);
        assert_eq!(dock_msgs[1]["hidden"], true);

        // A reloaded source must not get the hidden messages back; a dock still does.
        let mut again = hub.subscribe(client(ClientKind::Overlay));
        let init = &drain(&mut again)[0].1;
        assert_eq!(init["history"].as_array().unwrap().len(), 1);

        hub.unhide(&sel);
        assert!(!hub.is_muted(&sel));
        hub.push(msg("tw:4", "u1", "Ann"));
        assert_eq!(events(&mut overlay, "msg").len(), 1);
    }

    #[tokio::test]
    async fn moderator_deletions_stay_visible_to_docks_with_the_reason() {
        let (hub, clock) = hub();
        hub.push(msg("tw:1", "u1", "Ann"));
        clock.advance(10);
        hub.push(msg("tw:2", "u2", "Bob"));
        clock.advance(10);
        hub.push(msg("tw:3", "u1", "Ann"));
        hub.remove(&Selector::Id { id: "tw:1".into() }, Reason::DELETED);
        hub.remove(
            &Selector::User { platform: Platform::Twitch, channel: Some("chan".into()), user_id: "u1".into() },
            Reason::timeout(10.0),
        );

        let mut dock = hub.subscribe(client(ClientKind::Dock));
        let init = drain(&mut dock).remove(0).1;
        let ids: Vec<&str> = init["history"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["tw:1", "tw:2", "tw:3"]);
        // The earlier single deletion is upgraded to the timeout that followed.
        assert_eq!(
            init["deleted"],
            json!([{ "id": "tw:1", "reason": { "type": "timeout", "minutes": 10 } }, { "id": "tw:3", "reason": { "type": "timeout", "minutes": 10 } }])
        );

        let mut overlay = hub.subscribe(client(ClientKind::Overlay));
        let init = drain(&mut overlay).remove(0).1;
        assert_eq!(init["history"].as_array().unwrap().len(), 1);
        assert!(init.get("deleted").is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn featured_message_times_out_and_follows_the_queue() {
        let (hub, _) = hub();
        hub.set_featured_secs(15);
        hub.push(msg("tw:1", "u1", "Ann"));
        hub.push(msg("tw:2", "u2", "Bob"));
        assert_eq!(hub.feature("nope", false).unwrap_err(), FeatureError::NotFound);
        let (st, queued) = hub.feature("tw:1", false).unwrap();
        assert!(!queued);
        assert_eq!(st.current.unwrap().id, "tw:1");
        let (st, queued) = hub.feature("tw:2", true).unwrap();
        assert!(queued);
        assert_eq!(st.queue, 1);

        tokio::time::sleep(Duration::from_secs(16)).await;
        assert_eq!(hub.feature_state().current.unwrap().id, "tw:2");
        // Deleting what is on screen takes it off.
        hub.remove(&Selector::Id { id: "tw:2".into() }, Reason::DELETED);
        assert!(hub.feature_state().current.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_featured_message_can_have_its_own_time() {
        let (hub, _) = hub();
        hub.set_featured_secs(15);
        hub.push(msg("tw:1", "u1", "Ann"));
        hub.push(msg("tw:2", "u2", "Bob"));
        // Until removed, whatever the setting says.
        let (st, _) = hub.feature_for("tw:1", false, Some(0)).unwrap();
        assert_eq!(st.until, 0);
        // Queued with 5 s: shown for 5 s once the first one is taken off.
        assert!(hub.feature_for("tw:2", true, Some(5)).unwrap().1);
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(hub.feature_state().current.unwrap().id, "tw:1");
        hub.feature_next();
        let st = hub.feature_state();
        assert_eq!(st.current.unwrap().id, "tw:2");
        assert_eq!(st.until, hub.now() + 5000);
        tokio::time::sleep(Duration::from_secs(6)).await;
        assert!(hub.feature_state().current.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn queued_messages_outlive_the_history() {
        let (hub, _) = hub();
        hub.set_featured_secs(15);
        for i in 1..=4 {
            hub.push(msg(&format!("tw:q{i}"), &format!("u{i}"), "Ann"));
        }
        hub.feature("tw:q1", false).unwrap();
        for i in 2..=4 {
            assert!(hub.feature(&format!("tw:q{i}"), true).unwrap().1);
        }
        for i in 0..HISTORY_SIZE {
            hub.push(msg(&format!("tw:{i}"), "crowd", "Bob"));
        }
        assert!(hub.find("tw:q2").is_none());
        // Moderation of somebody else leaves the queue alone; of a waiting person, it does not.
        hub.remove(&Selector::Id { id: "tw:5".into() }, Reason::DELETED);
        assert_eq!(hub.feature_state().queue, 3);
        hub.hide(&HideSel::from_json(&json!({ "platform": "twitch", "userId": "u3" })).unwrap());
        assert_eq!(hub.feature_state().queue, 2);

        tokio::time::sleep(Duration::from_secs(16)).await;
        assert_eq!(hub.feature_state().current.unwrap().id, "tw:q2");
        tokio::time::sleep(Duration::from_secs(15)).await;
        assert_eq!(hub.feature_state().current.unwrap().id, "tw:q4");
        tokio::time::sleep(Duration::from_secs(15)).await;
        assert!(hub.feature_state().current.is_none());
    }

    #[tokio::test]
    async fn lookups_reach_further_back_than_a_new_page_sees() {
        let (hub, _) = hub();
        for i in 0..500 {
            let mut m = msg(&format!("tw:{i}"), "u", "Ann");
            m.hidden = i % 2 == 1;
            hub.push(m);
        }
        let ids = |kind| -> Vec<String> {
            let mut sub = hub.subscribe(client(kind));
            let init = drain(&mut sub).remove(0).1;
            init["history"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect()
        };
        let dock = ids(ClientKind::Dock);
        assert_eq!((dock.len(), dock[0].as_str(), dock[199].as_str()), (200, "tw:300", "tw:499"));
        // Hidden messages do not take the place of visible ones on stream.
        let overlay = ids(ClientKind::Overlay);
        assert_eq!((overlay.len(), overlay[0].as_str(), overlay[199].as_str()), (200, "tw:100", "tw:498"));
        // A row a dock still shows after 400 newer ones can be put on screen.
        assert!(hub.feature("tw:50", false).is_ok());
    }

    fn kept(hub: &Hub) -> Vec<String> {
        let init = drain(&mut hub.subscribe(client(ClientKind::Dock))).remove(0).1;
        init["kept"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect()
    }

    fn event(id: &str, kind: &str) -> Message {
        let mut m = msg(id, "giver", "Gil");
        m.event = Some(crate::model::EventInfo { kind: kind.into(), label: kind.into(), ..Default::default() });
        m
    }

    fn says(id: &str, text: &str) -> Message {
        Message { parts: vec![Part::text(text)], ..msg(id, "fan", "Fay") }
    }

    /// Fills the hub with messages nobody looks for.
    fn crowd(hub: &Hub, tag: &str, count: usize) {
        for i in 0..count {
            hub.push(msg(&format!("tw:{tag}{i}"), "crowd", "Bob"));
        }
    }

    fn find_names(hub: &Hub) {
        hub.set_mention_tests(|filters, me| {
            let words: Vec<String> = me.iter().chain(&strings(&filters["words"])).cloned().collect();
            (!words.is_empty()).then(|| {
                Box::new(move |m: &Message| words.iter().any(|w| m.plain_text().contains(w.as_str()))) as MentionTest
            })
        });
    }

    fn strings(v: &Value) -> Vec<String> {
        serde_json::from_value(v.clone()).unwrap_or_default()
    }

    #[tokio::test]
    async fn mentions_and_big_events_outlive_the_history() {
        let (hub, _) = hub();
        find_names(&hub);
        hub.set_me(vec!["Nia".into()]);
        hub.push(event("tw:sub", "sub"));
        hub.push(event("tw:reward", "reward"));
        hub.push(says("tw:hi", "hi Nia"));
        hub.push(Message { spam: Some(crate::model::Spam::Flood), ..says("tw:flood", "Nia Nia Nia") });
        assert!(kept(&hub).is_empty(), "they are in the history anyway");
        crowd(&hub, "a", INIT_HISTORY - 3);
        assert_eq!(kept(&hub), ["tw:sub"]);
        crowd(&hub, "b", 100);
        assert_eq!(kept(&hub), ["tw:sub", "tw:hi"]);
        crowd(&hub, "c", HISTORY_SIZE);
        assert_eq!(kept(&hub), ["tw:sub", "tw:hi"], "in order, also after they left the history");
        // What a dock shows can be put on screen.
        assert!(hub.feature("tw:hi", false).is_ok());

        // Only docks need them.
        let mut overlay = hub.subscribe(client(ClientKind::Overlay));
        assert!(drain(&mut overlay)[0].1.get("kept").is_none());
        let mut quiet = hub.subscribe(ClientInfo { history: false, ..client(ClientKind::Dock) });
        assert!(drain(&mut quiet)[0].1.get("kept").is_none());

        // A word added later is looked for in what is still there.
        hub.push(says("tw:cake", "cake time"));
        crowd(&hub, "d", INIT_HISTORY);
        assert_eq!(kept(&hub), ["tw:sub", "tw:hi"]);
        hub.set_filters(json!({ "words": ["cake"] }), None);
        assert_eq!(kept(&hub), ["tw:sub", "tw:hi", "tw:cake"]);
    }

    #[tokio::test]
    async fn kept_messages_can_be_removed_and_hidden() {
        let (hub, _) = hub();
        let ann = |id: &str| Message { user: msg("", "u1", "Ann").user, ..event(id, "bits") };
        for m in [ann("tw:1"), event("tw:2", "raid"), ann("tw:3"), event("tw:4", "sub")] {
            hub.push(m);
        }
        crowd(&hub, "a", HISTORY_SIZE);
        let hidden = hub.hide(&HideSel::Id("tw:4".into()));
        assert_eq!(hidden.count, 1);
        hub.remove(&Selector::Id { id: "tw:2".into() }, Reason::DELETED);
        hub.remove(
            &Selector::User { platform: Platform::Twitch, channel: Some("chan".into()), user_id: "u1".into() },
            Reason::timeout(10.0),
        );
        assert_eq!(kept(&hub), ["tw:4"]);
        let init = drain(&mut hub.subscribe(client(ClientKind::Dock))).remove(0).1;
        assert_eq!(init["kept"][0]["hidden"], true);
        // As with any other message, docks show what was removed.
        let deleted: Vec<&str> =
            init["deleted"].as_array().unwrap().iter().map(|d| d["id"].as_str().unwrap()).collect();
        assert_eq!(deleted, ["tw:2", "tw:1", "tw:3"]);
        hub.clear(Platform::Twitch, "chan");
        assert!(kept(&hub).is_empty());

        hub.push(event("tw:5", "sub"));
        crowd(&hub, "b", HISTORY_SIZE);
        assert_eq!(kept(&hub), ["tw:5"]);
        hub.clear_all();
        assert!(kept(&hub).is_empty());
    }

    #[tokio::test]
    async fn a_storm_of_subscriptions_leaves_the_mentions_in_place() {
        let (hub, _) = hub();
        find_names(&hub);
        hub.set_me(vec!["Nia".into()]);
        for i in 0..5 {
            hub.push(says(&format!("tw:hi{i}"), "hi Nia"));
        }
        for i in 0..KEPT_SIZE * 2 {
            hub.push(event(&format!("tw:sub{i}"), "sub"));
        }
        let check = |ids: Vec<String>| {
            assert_eq!(ids.len(), KEPT_SIZE);
            assert_eq!((ids[0].as_str(), ids[4].as_str()), ("tw:hi0", "tw:hi4"));
            assert_eq!(ids[KEPT_SIZE - 1], format!("tw:sub{}", KEPT_SIZE * 2 - 1));
        };
        crowd(&hub, "a", INIT_HISTORY);
        check(kept(&hub));
        crowd(&hub, "b", HISTORY_SIZE);
        check(kept(&hub));
    }

    #[tokio::test]
    async fn refusals_do_not_push_changes_out_of_the_journal() {
        let (hub, _) = hub();
        hub.modlog(Platform::Twitch, "mod", true, "changed");
        for i in 0..MODLOG_SIZE * 2 {
            hub.modlog(Platform::Twitch, "viewer", false, &format!("refused {i}"));
        }
        let journal = |hub: &Hub| -> Vec<String> { hub.inner.lock().journal.iter().map(|e| e.text.clone()).collect() };
        let now = journal(&hub);
        assert_eq!((now.len(), now[0].as_str()), (MODLOG_SIZE, "changed"));
        assert_eq!(now[MODLOG_SIZE - 1], format!("refused {}", MODLOG_SIZE * 2 - 1));
        for i in 0..MODLOG_SIZE {
            hub.modlog(Platform::Twitch, "mod", true, &format!("change {i}"));
        }
        assert_eq!(journal(&hub)[0], "change 0", "with changes only, the oldest goes");
    }

    #[tokio::test]
    async fn stored_hooks_see_messages_once_they_can_be_found() {
        let (hub, _) = hub();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (weak, log) = (Arc::downgrade(&hub), seen.clone());
        hub.add_stored_hook(move |m| {
            let hub = weak.upgrade().unwrap();
            log.lock().push((m.id.clone(), hub.find(&m.id).is_some()));
        });
        hub.push(msg("tw:1", "u1", "Ann"));
        let mut t = msg("test:1:0", "u", "Ann");
        t.test = true;
        hub.push(t);
        assert_eq!(*seen.lock(), [("tw:1".to_string(), true)]);
    }

    #[tokio::test]
    async fn views_get_their_own_look() {
        let (hub, _) = hub();
        hub.set_settings(json!({ "size": 20 }), None);
        hub.set_view("src-a", json!({ "size": 40 }));
        let mut a =
            hub.subscribe(ClientInfo { kind: ClientKind::Overlay, view: Some("src-a".into()), ..Default::default() });
        let mut plain = hub.subscribe(client(ClientKind::Overlay));
        assert_eq!(drain(&mut a)[0].1["settings"]["size"], 40);
        assert_eq!(drain(&mut plain)[0].1["settings"]["size"], 20);
        hub.set_view("src-a", json!({ "size": 44 }));
        hub.set_settings(json!({ "size": 22 }), Some("tab"));
        assert_eq!(events(&mut a, "settings"), [json!({ "settings": { "size": 44 }, "view": "src-a" })]);
        assert_eq!(events(&mut plain, "settings"), [json!({ "settings": { "size": 22 }, "origin": "tab" })]);
    }

    #[tokio::test]
    async fn statuses_and_streamer_names() {
        let (hub, _) = hub();
        let mut dock = hub.subscribe(client(ClientKind::Dock));
        hub.set_me(vec!["macksos".into()]);
        hub.set_status("youtube:ch:UCabc", Status::new("youtube", "Стример", State::Ok, "В эфире"));
        hub.set_status("youtube:ch:UCabc", Status::new("youtube", "Стример", State::Ok, "В эфире"));
        let all = drain(&mut dock);
        let me: Vec<&Value> = all.iter().filter(|(e, _)| e == "me").map(|(_, d)| d).collect();
        assert_eq!(me, [&json!({ "me": ["macksos"] }), &json!({ "me": ["macksos", "Стример"] })]);
        hub.drop_status("youtube:ch:UCabc");
        assert_eq!(events(&mut dock, "me"), [json!({ "me": ["macksos"] })]);
        assert!(hub.statuses().is_empty());
    }

    #[tokio::test]
    async fn a_page_that_stops_reading_is_cut_off() {
        let (hub, _) = hub();
        let mut slow = hub.subscribe(client(ClientKind::Overlay));
        let big = "x".repeat(300_000);
        for i in 0..6 {
            let mut m = msg(&format!("tw:{i}"), "u", "Ann");
            m.parts = vec![Part::text(big.clone())];
            hub.push(m);
        }
        assert_eq!(hub.counts().overlay, 0);
        // What was queued before the cut is still delivered, then the stream ends.
        let mut n = 0;
        while slow.try_recv().is_some() {
            n += 1;
        }
        assert!(n >= 4);
    }

    #[tokio::test]
    async fn test_messages_are_not_history_but_can_be_featured() {
        let (hub, _) = hub();
        let mut m = msg("test:1:0", "u", "Ann");
        m.test = true;
        hub.push(m.clone());
        hub.push(m);
        assert!(hub.history().is_empty());
        assert!(hub.feature("test:1:0", false).is_ok());
        hub.clear_all();
        assert!(hub.feature_state().current.is_none());
        assert_eq!(hub.feature("test:1:0", false).unwrap_err(), FeatureError::NotFound);
    }
}
