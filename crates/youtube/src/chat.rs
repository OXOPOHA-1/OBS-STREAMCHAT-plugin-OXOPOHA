//! Reading the chat of one broadcast.
//!
//! The chat page (`/live_chat?v=…`) gives the first continuation token; from then on
//! `live_chat/get_live_chat` is polled every 1–2 seconds, each answer carrying new items and the
//! next token. The first answer after connecting is the chat's recent history: what of it is shown
//! is decided by [`ChatReader::history_filter`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_core::model::{Platform, Reason, Selector, State, StreamInfo};
use streamchat_core::t;
use tokio::task::AbortHandle;

use crate::context::{Cancel, YouTube};
use crate::message::{cont_of, item_ts, runs_text, to_message};
use crate::texts::Problem;
use crate::web::{at, scrape_initial_data, truthy, truthy_text};

/// Items older than this (YouTube's clock) are never shown from history.
const HISTORY_MAX_AGE_MS: i64 = 3 * 60_000;
/// After a restart, the record on disk is trusted only if the program was closed this briefly.
const DISK_RECORD_MAX_AGE_MS: u64 = 2 * 60_000;
/// In a busy chat YouTube delivers some items (donations too) up to a minute late: when the record
/// says what was shown, anything this much older than the newest shown item may still be new.
const LATE_ITEMS_MS: i64 = 90_000;
/// A chat that was off: what is in it now was written after it was turned on, give or take this.
const CHAT_ON_MARGIN_MS: i64 = 5_000;
/// A poll running this long flips the status to "YouTube is slow to answer".
const HANG_AFTER: Duration = Duration::from_secs(12);
const CHAT_OFF_RECHECK: Duration = Duration::from_secs(30);

/// A chat that gave nothing this many times in a row, each time with a freshly loaded page, is over.
const EMPTY_ROUNDS: u32 = 3;
const RELOAD_AFTER: Duration = Duration::from_secs(1);

/// How a chat stopped by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EndReason {
    /// YouTube says the broadcast is over (or replays it).
    Ended,
    /// The player says the broadcast is over; the chat was closed without waiting for YouTube to
    /// stop serving it (it does for minutes).
    Finished,
    /// There is no chat, and nobody knows whether there is a broadcast (see
    /// [`ChatSetup::unconfirmed`]).
    NoChat,
}

/// How a run of polls stopped.
enum Polled {
    /// The connection is lost.
    Lost,
    /// YouTube answered without a next poll. The broadcast is over, or the token went stale (the
    /// computer slept, say). `answered`: there were good answers before that one.
    NoNext { answered: bool },
}

pub(crate) type OnChange = Box<dyn Fn() + Send + Sync>;
pub(crate) type OnEnd = Box<dyn Fn(EndReason) + Send + Sync>;

/// How a reader is set up by its owner.
pub(crate) struct ChatSetup {
    pub title: String,
    pub upcoming: bool,
    /// Items newer than this (YouTube's clock, ms) are new to us; `0` = nothing from history.
    pub since: i64,
    /// The player told nothing about the video: it may not be live at all. Without a chat the
    /// reader then ends instead of waiting for the chat to be turned on.
    pub unconfirmed: bool,
    /// `Message::channel` of every message.
    pub channel_label: String,
    /// `Message::source` of every message.
    pub source: String,
    /// The status of this chat changed.
    pub on_change: OnChange,
    /// The chat ended by itself (not called after [`ChatReader::stop`]).
    pub on_end: OnEnd,
}

/// The next poll.
#[derive(Debug, PartialEq)]
pub(crate) struct Next {
    pub continuation: String,
    timeout_ms: Option<f64>,
}

impl Next {
    /// YouTube suggests a delay; the chat is polled every 1–2 seconds whatever it says.
    fn delay(&self) -> Duration {
        let ms = self.timeout_ms.filter(|t| *t != 0.0 && !t.is_nan()).unwrap_or(1500.0);
        Duration::from_millis(ms.clamp(1000.0, 2000.0) as u64)
    }
}

enum Init {
    Continuation(String),
    /// The broadcast is live but has no chat; YouTube's explanation.
    Unavailable(String),
    Ended,
}

struct Status {
    title: String,
    upcoming: bool,
    state: State,
    text: String,
    ended: bool,
    /// The last network problem while the chat does not load.
    net_error: Option<Problem>,
    /// The broadcast is live but its chat is off: YouTube's text.
    chat_off: Option<String>,
    /// When (local clock) the chat was first seen off.
    off_since: u64,
    /// How many player checks in a row said "not live".
    not_live: u32,
    unconfirmed: bool,
}

/// Ids already handled, oldest first, and ids of replacements shown under a placeholder's id.
#[derive(Default)]
struct Handled {
    seen: HashSet<String>,
    order: VecDeque<String>,
    /// A replacement's own id → the placeholder id it is shown under.
    alias: HashMap<String, String>,
    alias_order: VecDeque<String>,
}

impl Handled {
    fn insert(&mut self, id: &str) {
        if self.seen.insert(id.to_string()) {
            self.order.push_back(id.to_string());
        }
    }

    fn trim(&mut self) {
        if self.seen.len() > 5000 {
            while self.order.len() > 2500 {
                if let Some(old) = self.order.pop_front() {
                    self.seen.remove(&old);
                }
            }
        }
        if self.alias.len() > 500 {
            while self.alias_order.len() > 250 {
                if let Some(old) = self.alias_order.pop_front() {
                    self.alias.remove(&old);
                }
            }
        }
    }
}

/// Counts for one batch of actions.
#[derive(Default)]
struct Tally {
    shown: u32,
    hidden: u32,
    /// The time of the previous item, for items without one (gifts).
    last_ts: i64,
}

/// `show(id, ts)`: whether an item of the chat history is shown.
type Show = dyn Fn(&str, i64) -> bool + Send;
type HistoryFilter = Box<Show>;

pub(crate) struct ChatReader {
    yt: Arc<YouTube>,
    video_id: String,
    channel_label: String,
    source: Mutex<String>,
    since: i64,
    on_change: OnChange,
    on_end: OnEnd,
    cancel: Cancel,
    token: AtomicU64,
    status: Mutex<Status>,
    handled: Mutex<Handled>,
    task: Mutex<Option<AbortHandle>>,
}

impl ChatReader {
    pub fn new(yt: Arc<YouTube>, video_id: &str, setup: ChatSetup) -> Arc<ChatReader> {
        Arc::new(ChatReader {
            yt,
            video_id: video_id.to_string(),
            channel_label: setup.channel_label,
            source: Mutex::new(setup.source),
            since: setup.since,
            on_change: setup.on_change,
            on_end: setup.on_end,
            cancel: Cancel::new(),
            token: AtomicU64::new(0),
            status: Mutex::new(Status {
                title: setup.title,
                upcoming: setup.upcoming,
                state: State::Connecting,
                text: t!("YouTube.Chat.Connecting"),
                ended: false,
                net_error: None,
                chat_off: None,
                off_since: 0,
                not_live: 0,
                unconfirmed: setup.unconfirmed,
            }),
            handled: Mutex::new(Handled::default()),
            task: Mutex::new(None),
        })
    }

    /// Starts reading. Does nothing once [`ChatReader::stop`] was called: an owner may be stopped
    /// on another thread while it is starting a reader.
    pub fn start(self: &Arc<Self>) {
        // `start` and `stop` run one at a time (under this lock), so a reader is never registered
        // as reading after it was stopped.
        let mut task = self.task.lock();
        if self.cancel.is_cancelled() {
            return;
        }
        self.token.store(self.yt.start_reading(&self.video_id), Ordering::Relaxed);
        let me = self.clone();
        let handle = self.yt.svc.rt.spawn(async move {
            let cancel = me.cancel.clone();
            tokio::select! {
                _ = cancel.cancelled() => {}
                _ = me.run() => {}
            }
        });
        *task = Some(handle.abort_handle());
    }

    pub fn stop(&self) {
        self.cancel.cancel();
        let mut task = self.task.lock();
        if let Some(t) = task.take() {
            t.abort();
        }
        self.yt.stop_reading(&self.video_id, self.token.load(Ordering::Relaxed));
    }

    /// The player says the broadcast is over: close the chat without waiting for YouTube to stop
    /// serving it.
    pub fn finish(&self) {
        self.set(State::Wait, t!("YouTube.Chat.Ended"));
        self.end(EndReason::Finished);
        self.cancel.cancel();
    }

    /// The channel of the broadcast became known: `Message::source` of every message from now on.
    pub fn set_source(&self, source: String) {
        *self.source.lock() = source;
    }

    /// The scheduled broadcast started (or not).
    pub fn set_upcoming(&self, upcoming: bool) {
        let mut st = self.status.lock();
        if st.upcoming == upcoming {
            return;
        }
        st.upcoming = upcoming;
        if st.state == State::Ok {
            st.text = t!("YouTube.Chat.Connected");
        }
        drop(st);
        (self.on_change)();
    }

    pub fn info(&self) -> StreamInfo {
        let st = self.status.lock();
        StreamInfo {
            id: self.video_id.clone(),
            title: st.title.clone(),
            url: format!("https://youtu.be/{}", self.video_id),
            state: st.state,
            text: st.text.clone(),
            upcoming: st.upcoming,
        }
    }

    pub fn upcoming(&self) -> bool {
        self.status.lock().upcoming
    }

    pub fn net_error(&self) -> Option<Problem> {
        self.status.lock().net_error.clone()
    }

    pub fn chat_off(&self) -> Option<String> {
        self.status.lock().chat_off.clone()
    }

    pub fn not_live(&self) -> u32 {
        self.status.lock().not_live
    }

    pub fn set_not_live(&self, n: u32) {
        self.status.lock().not_live = n;
    }

    pub fn unconfirmed(&self) -> bool {
        self.status.lock().unconfirmed
    }

    /// The player says the broadcast is there after all.
    pub fn confirm(&self) {
        self.status.lock().unconfirmed = false;
    }

    fn set(&self, state: State, text: String) {
        let mut st = self.status.lock();
        if st.state == state && st.text == text {
            return;
        }
        st.state = state;
        st.text = text;
        drop(st);
        (self.on_change)();
    }

    fn end(&self, reason: EndReason) {
        {
            let mut st = self.status.lock();
            if st.ended {
                return;
            }
            st.ended = true;
        }
        self.yt.stop_reading(&self.video_id, self.token.load(Ordering::Relaxed));
        if !self.cancel.is_cancelled() {
            (self.on_end)(reason);
        }
    }

    /// The broadcast is over, as the chat itself tells.
    fn over(&self) {
        self.set(State::Wait, t!("YouTube.Chat.Ended"));
        self.end(EndReason::Ended);
    }

    async fn player_says_over(&self) -> bool {
        let info = self.yt.video_info(&self.video_id).await;
        info.is_ok_and(|i| i.channel_id.is_some() && !i.live && !i.upcoming)
    }

    fn ok_text(&self) -> String {
        if self.upcoming() { t!("YouTube.Chat.ConnectedUpcoming") } else { t!("YouTube.Chat.Connected") }
    }

    // ---- the loop

    async fn run(&self) {
        let yt = &self.yt;
        let mut failures: u64 = 0;
        let mut off_checks: u64 = 0;
        // Rounds in a row that ended without a next poll, the one that worked before them included.
        let mut empty: u32 = 0;
        loop {
            let init = match self.init().await {
                Ok(init) => init,
                Err(e) => {
                    // No connection, or YouTube does not answer: keep the broadcast, retry less and
                    // less often but at least every 30 s. Only YouTube saying so ends a chat.
                    failures += 1;
                    if failures == 1 || failures.is_multiple_of(10) {
                        log::info!(target: "youtube", "{}: chat does not load ({e}), retrying", self.video_id);
                    }
                    self.status.lock().net_error = Some(e);
                    self.set(State::Error, t!("YouTube.Chat.NoConnection"));
                    yt.nap(Duration::from_millis((5000 * failures).min(30_000))).await;
                    continue;
                }
            };
            self.status.lock().net_error = None;
            match init {
                Init::Unavailable(text) => {
                    if self.unconfirmed() {
                        return self.end(EndReason::NoChat);
                    }
                    // A chat that was just being read and is gone: most likely the broadcast ended.
                    let was_read = std::mem::take(&mut empty) > 0;
                    off_checks += 1;
                    if (was_read || off_checks.is_multiple_of(4)) && self.player_says_over().await {
                        return self.over();
                    }
                    // Live without chat (turned off for the broadcast): wait until it is turned on.
                    {
                        let mut st = self.status.lock();
                        if st.chat_off.is_none() {
                            log::info!(target: "youtube", "{}: chat unavailable ({text}), waiting", self.video_id);
                        }
                        if st.off_since == 0 {
                            st.off_since = yt.now();
                        }
                        st.chat_off = Some(text.clone());
                    }
                    self.set(State::Error, text);
                    yt.nap(CHAT_OFF_RECHECK).await;
                    continue;
                }
                Init::Ended => return self.over(),
                Init::Continuation(cont) => {
                    if self.status.lock().chat_off.take().is_some() {
                        log::info!(target: "youtube", "{}: chat turned on", self.video_id);
                    }
                    if let Polled::NoNext { answered } = self.poll(cont, &mut failures).await {
                        // One odd answer does not end a chat: the page tells whether it is over.
                        empty = if answered { 1 } else { empty + 1 };
                        if empty >= EMPTY_ROUNDS || (empty > 1 && self.player_says_over().await) {
                            return self.over();
                        }
                        log::info!(target: "youtube", "{}: no next poll in the answer, reloading the chat", self.video_id);
                        yt.nap(RELOAD_AFTER).await;
                        continue;
                    }
                }
            }
            failures += 1;
            yt.nap(Duration::from_millis((3000 * failures).min(30_000))).await;
        }
    }

    /// Polls until YouTube names no next poll or the connection is lost.
    async fn poll(&self, mut cont: String, failures: &mut u64) -> Polled {
        let mut first = true;
        let mut errors: u64 = 0;
        self.set(State::Ok, self.ok_text());
        loop {
            let res = match self.get_live_chat(&cont).await {
                Ok(res) => {
                    errors = 0;
                    *failures = 0;
                    let state = {
                        let mut st = self.status.lock();
                        st.net_error = None;
                        st.state
                    };
                    if state != State::Ok {
                        self.set(State::Ok, self.ok_text());
                    }
                    res
                }
                Err(e) => {
                    errors += 1;
                    if errors >= 2 || e.is_timeout() {
                        self.status.lock().net_error = Some(e);
                        self.set(State::Error, t!("YouTube.Chat.NoConnection"));
                    }
                    if errors >= 4 {
                        return Polled::Lost;
                    }
                    self.yt.nap(Duration::from_millis(2000 * errors)).await;
                    continue;
                }
            };
            let Some(next) = self.take(&res, first) else { return Polled::NoNext { answered: !first } };
            first = false;
            tokio::time::sleep(next.delay()).await;
            cont = next.continuation;
        }
    }

    /// One poll. A request that hangs (this is what throttling looks like) does not leave
    /// "Connected" on screen for half a minute.
    async fn get_live_chat(&self, cont: &str) -> Result<Value, Problem> {
        let req = self.yt.innertube("live_chat/get_live_chat", json!({ "continuation": cont }));
        tokio::pin!(req);
        tokio::select! {
            res = &mut req => return res,
            _ = tokio::time::sleep(HANG_AFTER) => {}
        }
        self.status.lock().net_error = Some(Problem::Hang);
        self.set(State::Error, t!("YouTube.Chat.Hang"));
        req.await
    }

    /// Loads the chat page and finds the continuation of the full chat (not "Top chat").
    async fn init(&self) -> Result<Init, Problem> {
        let html = self.yt.chat_page(&self.video_id).await?;
        // A page without data (cut off, a stub) is a failure like a lost connection.
        let data = scrape_initial_data(&html).ok_or_else(|| Problem::Bad("chat page came without data".into()))?;
        let data: Value = serde_json::from_str(data).map_err(|e| Problem::Bad(format!("chat page data: {e}")))?;
        let Some(lcr) = at(&data, &["contents", "liveChatRenderer"]).filter(|v| truthy(Some(v))) else {
            let text = runs_text(at(&data, &["contents", "messageRenderer", "text"]));
            return Ok(Init::Unavailable(if text.is_empty() { t!("YouTube.Chat.Unavailable") } else { text }));
        };
        if truthy(lcr.get("isReplay")) || truthy(at(lcr, &["continuations", "0", "liveChatReplayContinuationData"])) {
            return Ok(Init::Ended);
        }
        let path = ["header", "liveChatHeaderRenderer", "viewSelector", "sortFilterSubMenuRenderer", "subMenuItems"];
        let items = at(lcr, &path).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let all = items.iter().find(|i| !truthy(i.get("selected"))).or_else(|| items.get(1));
        all.and_then(|a| truthy_text(at(a, &["continuation", "reloadContinuationData", "continuation"])))
            .or_else(|| cont_of(at(lcr, &["continuations", "0"])).and_then(|c| truthy_text(c.get("continuation"))))
            .map(Init::Continuation)
            .ok_or_else(|| Problem::Bad("no continuation on the chat page".into()))
    }

    // ---- answers

    /// Handles a `get_live_chat` answer. Returns the next poll, or `None` when YouTube names none
    /// (usually because the broadcast is over). `first` marks the first answer after connecting, which holds the chat's history.
    pub fn take(&self, res: &Value, first: bool) -> Option<Next> {
        self.yt.svc.raw("youtube", || res.to_string());
        let lc = at(res, &["continuationContents", "liveChatContinuation"]).filter(|v| truthy(Some(v)))?;
        let c0 = at(lc, &["continuations", "0"]);
        let next = cont_of(c0)?;
        let continuation = truthy_text(next.get("continuation"))?;
        if truthy(c0.and_then(|c| c.get("liveChatReplayContinuationData"))) {
            return None;
        }
        let timeout_ms = match next.get("timeoutMs") {
            Some(Value::Number(n)) => n.as_f64(),
            Some(Value::String(s)) => s.trim().parse().ok(),
            _ => None,
        };
        let actions = lc.get("actions").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let filter = first.then(|| self.history_filter());
        self.handle_actions(actions, filter.as_deref());
        self.yt.touch_seen(&self.video_id);
        Some(Next { continuation, timeout_ms })
    }

    /// What to show from the chat history in the first answer after connecting:
    ///
    /// * this broadcast was shown before (before a reconnect, or before a restart less than two
    ///   minutes ago): everything not shown yet;
    /// * the broadcast was found while the program was running (it just started), or its chat was
    ///   just turned on: everything since then;
    /// * the program was just started in the middle of a broadcast: nothing (old messages are not
    ///   dumped on screen).
    ///
    /// Never anything older than three minutes.
    fn history_filter(&self) -> HistoryFilter {
        let yt = &self.yt;
        let floor = yt.yt_now() - HISTORY_MAX_AGE_MS;
        let now = yt.now();
        let record = yt.seen_entry(&self.video_id, |e| {
            let e = e.filter(|e| !e.disk || now.saturating_sub(e.at) < DISK_RECORD_MAX_AGE_MS)?;
            Some((e.ids.iter().cloned().collect::<HashSet<String>>(), (e.ts - LATE_ITEMS_MS).max(floor)))
        });
        if let Some((ids, from)) = record {
            return Box::new(move |id, ts| !ids.contains(id) && (ts == 0 || ts > from));
        }
        let off_since = self.status.lock().off_since;
        let chat_on = if off_since > 0 { yt.to_yt(off_since) - CHAT_ON_MARGIN_MS } else { 0 };
        let since = self.since.max(chat_on);
        if since != 0 {
            let from = since.max(floor);
            return Box::new(move |_, ts| ts > from);
        }
        Box::new(|_, _| false)
    }

    /// `show(id, ts)`: whether to show an item of the history; `None` shows everything new.
    fn handle_actions(&self, actions: &[Value], show: Option<&Show>) {
        let mut tally = Tally::default();
        for a in actions {
            let get = |k: &str| a.get(k).filter(|v| truthy(Some(v)));
            if let Some(add) = get("addChatItemAction") {
                self.add(add.get("item"), None, show, &mut tally);
            } else if let Some(rep) = get("replaceChatItemAction") {
                // A held message (slow mode, moderator review): YouTube first sends a placeholder,
                // then replaces it with the real message. The placeholder is not shown, the
                // replacement is.
                if let Some(target) = truthy_text(rep.get("targetItemId")) {
                    self.add(rep.get("replacementItem"), Some(&target), show, &mut tally);
                }
            } else if let Some(del) = get("markChatItemAsDeletedAction").or_else(|| get("removeChatItemAction")) {
                if let Some(id) = truthy_text(del.get("targetItemId")) {
                    self.remove(&format!("yt:{id}"));
                }
            } else if let Some(del) =
                get("markChatItemsByAuthorAsDeletedAction").or_else(|| get("removeChatItemByAuthorAction"))
            {
                // YouTube removes a banned and a timed-out author's messages the same way.
                if let Some(user_id) = truthy_text(del.get("externalChannelId")) {
                    let sel = Selector::User { platform: Platform::Youtube, channel: None, user_id };
                    self.yt.svc.hub.remove(&sel, Reason::BAN);
                }
            }
        }
        self.handled.lock().trim();
        if show.is_some() && tally.shown > 0 {
            log::info!(
                target: "youtube",
                "{}: showed {} missed items from the chat history, skipped {} old ones",
                self.video_id,
                tally.shown,
                tally.hidden
            );
        }
    }

    /// A new item; `target` is the placeholder it replaces (it is then shown under that id).
    fn add(&self, item: Option<&Value>, target: Option<&str>, show: Option<&Show>, tally: &mut Tally) {
        let Some(item) = item else { return };
        let Some(mut msg) = to_message(item, &self.channel_label, &*self.yt.svc.emotes) else { return };
        msg.source = self.source.lock().clone();
        let own = msg.id.clone();
        if let Some(target) = target {
            msg.id = format!("yt:{target}");
        }
        {
            let mut h = self.handled.lock();
            // A replacement of a message already shown (approved while visible anyway): not again.
            if h.seen.contains(&msg.id) || h.seen.contains(&own) {
                return;
            }
            h.insert(&msg.id);
            if own != msg.id {
                h.insert(&own);
                if h.alias.insert(own.clone(), msg.id.clone()).is_none() {
                    h.alias_order.push_back(own.clone());
                }
            }
        }
        let own_ts = item_ts(item);
        let ts = if own_ts != 0 { own_ts } else { tally.last_ts };
        if own_ts != 0 {
            tally.last_ts = own_ts;
        }
        let ok = show.is_none_or(|f| f(&msg.id, ts) && (own == msg.id || f(&own, ts)));
        self.yt.mark_seen(&self.video_id, own_ts, &msg.id);
        if own != msg.id {
            self.yt.mark_seen(&self.video_id, own_ts, &own);
        }
        if !ok {
            tally.hidden += 1;
            return;
        }
        let id = msg.id.clone();
        let hub = &self.yt.svc.hub;
        hub.push(msg);
        tally.shown += 1;
        // A moderator command goes to disk at once: after a crash it must not run a second time.
        if hub.find(&id).is_some_and(|m| m.cmd) {
            self.yt.save_seen_now();
        }
    }

    /// A moderator deleted a message (also under the id it is shown with, if it replaced a placeholder).
    fn remove(&self, id: &str) {
        let hub = &self.yt.svc.hub;
        hub.remove(&Selector::Id { id: id.to_string() }, Reason::DELETED);
        let alias = self.handled.lock().alias.get(id).cloned();
        if let Some(alias) = alias {
            hub.remove(&Selector::Id { id: alias }, Reason::DELETED);
        }
    }
}
