//! A channel watcher: finds every live (and scheduled) broadcast of a channel and reads its chat.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_core::model::{State, Status};
use streamchat_core::{Connector, t};
use tokio::sync::Notify;
use tokio::task::AbortHandle;

use crate::chat::{ChatReader, ChatSetup, EndReason};
use crate::context::{Cancel, YT, YouTube, channel_source};
use crate::input::ChannelEntry;
use crate::texts::{Line, Problem, chat_off, net_problem, refused};
use crate::web::{at, is_channel_id, is_video_id, truthy, truthy_text};

/// The "Streams" tab of a channel page.
const STREAMS_TAB_PARAMS: &str = "EgdzdHJlYW1z8gYECgJ6AA==";
/// Broadcasts read at once per channel.
const MAX_STREAMS: usize = 5;
/// The channel is checked this often, also while a broadcast is being read: a restarted broadcast
/// (a new video id) is found at once.
const CHECK_EVERY: Duration = Duration::from_secs(20);
/// A channel that does not exist will hardly appear by itself: check rarely.
const CHECK_AFTER_USER_ERROR: Duration = Duration::from_secs(5 * 60);
/// A candidate that is not live is not looked at again for this long.
const NOT_LIVE_SKIP_MS: u64 = 10 * 60_000;
/// The same for one that may be live after all: its channel names it as live, the player told
/// nothing about it, or its chat just closed. A wrong guess costs one request.
const DOUBTFUL_SKIP_MS: u64 = 60_000;
const CHECK_AFTER_REFUSAL: Duration = Duration::from_secs(60);
/// How long the channel's status speaks of a refusal: past the next try, which repeats it.
const REFUSED_SHOWN_MS: u64 = 3 * 60_000;

/// A video that may be a broadcast of the channel.
struct Candidate {
    id: String,
    /// YouTube names it as the channel's live broadcast (as opposed to a link entered by hand).
    named_live: bool,
}

fn add(list: &mut Vec<Candidate>, id: &str, named_live: bool) {
    match list.iter_mut().find(|c| c.id == id) {
        Some(c) => c.named_live |= named_live,
        None => list.push(Candidate { id: id.to_string(), named_live }),
    }
}

/// Why a check brought nothing: shown with a hint.
#[derive(Clone, Debug, PartialEq)]
enum CheckError {
    ChannelNotFound,
    VideoNotFound,
    /// The player tells nothing about the entered video; YouTube's reason.
    Refused(String),
    Net(Problem),
}

impl CheckError {
    /// When to check again.
    fn retry_after(&self) -> Duration {
        match self {
            CheckError::ChannelNotFound | CheckError::VideoNotFound => CHECK_AFTER_USER_ERROR,
            CheckError::Refused(_) => CHECK_AFTER_REFUSAL,
            CheckError::Net(_) => CHECK_EVERY,
        }
    }

    fn line(&self, yt: &YouTube) -> Line {
        let (text, hint) = match self {
            CheckError::ChannelNotFound => ("YouTube.Error.ChannelNotFound", "YouTube.Error.ChannelNotFoundHint"),
            CheckError::VideoNotFound => ("YouTube.Error.VideoNotFound", "YouTube.Error.VideoNotFoundHint"),
            CheckError::Refused(reason) => return refused(reason),
            CheckError::Net(p) => return net_problem(p, yt.route_kind(), false),
        };
        Line { text: t!(text), detail: Some(t!(hint)) }
    }
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CheckError::ChannelNotFound => f.write_str("channel not found"),
            CheckError::VideoNotFound => f.write_str("video not found"),
            CheckError::Refused(reason) => write!(f, "the player refuses: {reason}"),
            CheckError::Net(p) => write!(f, "{p}"),
        }
    }
}

struct ChannelState {
    channel_id: Option<String>,
    name: String,
    pollers: Vec<(String, Arc<ChatReader>)>,
    /// Video id → until when (local ms) it is not looked at.
    skip: HashMap<String, u64>,
    /// Broadcast links entered instead of (or besides) the channel: checked with its broadcasts.
    videos: Vec<String>,
    from_video: bool,
    /// The entered link is an ordinary video, not a broadcast.
    plain_video: bool,
    /// A `UC…` entered by hand is checked to exist first.
    verified: bool,
    /// Another watcher polls the same channel (entered in another form); this one waits to take over.
    dup: bool,
    /// The watcher that already got this one's broadcast links.
    handed_to: Weak<ChannelInner>,
    /// The player tells nothing about a broadcast of the channel: YouTube's reason, and until when
    /// (local ms) it is worth showing.
    refused: Option<(String, u64)>,
    /// Check again right away, without the pause.
    soon: bool,
    cycle: u64,
    error: Option<CheckError>,
    /// Everything in a chat from this moment on is new to us.
    started_at: u64,
    /// When (local) the channel was last checked successfully.
    ok_at: u64,
    /// A broadcast of this channel is read through a separately entered link.
    elsewhere: bool,
}

/// Watches one channel. Connector key: `youtube:ch:<channel id | url | v:<video id>>`.
pub struct ChannelWatcher {
    inner: Arc<ChannelInner>,
}

pub(crate) struct ChannelInner {
    yt: Arc<YouTube>,
    key: String,
    entry: ChannelEntry,
    cancel: Cancel,
    wake: Notify,
    st: Mutex<ChannelState>,
    task: Mutex<Option<AbortHandle>>,
    me: Weak<ChannelInner>,
}

impl ChannelWatcher {
    pub(crate) fn new(yt: Arc<YouTube>, entry: ChannelEntry) -> Arc<ChannelWatcher> {
        let now = yt.now();
        let st = ChannelState {
            channel_id: entry.channel_id.clone(),
            name: entry.label.clone(),
            pollers: Vec::new(),
            skip: HashMap::new(),
            videos: entry.video_id.iter().cloned().collect(),
            from_video: entry.video_id.is_some(),
            plain_video: false,
            verified: entry.channel_id.is_none(),
            dup: false,
            handed_to: Weak::new(),
            refused: None,
            soon: false,
            cycle: 0,
            error: None,
            started_at: now,
            ok_at: 0,
            elsewhere: false,
        };
        let inner = Arc::new_cyclic(|me| ChannelInner {
            yt,
            key: entry.key(),
            entry,
            cancel: Cancel::new(),
            wake: Notify::new(),
            st: Mutex::new(st),
            task: Mutex::new(None),
            me: me.clone(),
        });
        Arc::new(ChannelWatcher { inner })
    }
}

impl Connector for ChannelWatcher {
    fn key(&self) -> &str {
        &self.inner.key
    }

    fn start(self: Arc<Self>) {
        let inner = self.inner.clone();
        let task = self.inner.yt.svc.rt.spawn(async move {
            let cancel = inner.cancel.clone();
            tokio::select! {
                _ = cancel.cancelled() => {}
                _ = inner.run() => {}
            }
        });
        *self.inner.task.lock() = Some(task.abort_handle());
    }

    fn stop(&self) {
        self.inner.stop();
    }

    /// "Find the stream now", also what the start of a stream in OBS calls: the videos passed over
    /// lately are looked at again too.
    fn refresh(&self) {
        self.inner.st.lock().skip.clear();
        self.inner.refresh();
    }
}

impl ChannelInner {
    fn stop(&self) {
        self.cancel.cancel();
        if let Some(t) = self.task.lock().take() {
            t.abort();
        }
        // The watcher's task may still be running on another thread until its next await. Both
        // starting a reader and publishing check `cancel` under the state lock, so once the lock
        // is taken here nothing new starts and no status appears after it is dropped.
        let channel_id = {
            let mut st = self.st.lock();
            for (_, p) in std::mem::take(&mut st.pollers) {
                p.stop();
            }
            self.yt.svc.hub.drop_status(&self.key);
            st.channel_id.clone()
        };
        // Not under the state lock: `claim` takes the owners lock first, then a watcher's state.
        if let Some(id) = channel_id {
            let mut owners = self.yt.owners.lock();
            if owners.get(&id).is_some_and(|w| w.ptr_eq(&self.me)) {
                owners.remove(&id);
                drop(owners);
                self.yt.released.notify_waiters();
            }
        }
    }

    fn refresh(&self) {
        self.st.lock().cycle = 0;
        self.wake.notify_one();
    }

    /// `true` while this watcher is the one polling its channel.
    pub(crate) fn is_active(&self) -> bool {
        !self.cancel.is_cancelled() && !self.st.lock().dup
    }

    /// A link to a broadcast of this channel was entered separately, and the player says it is live
    /// or scheduled: read it here (once per channel), whatever was thought of it before. `false`
    /// when this watcher reads as many broadcasts as it may.
    pub(crate) fn adopt_video(&self, id: &str) -> bool {
        let mut st = self.st.lock();
        if st.pollers.iter().any(|(v, _)| v == id) {
            return true;
        }
        if st.pollers.len() >= MAX_STREAMS {
            return false;
        }
        let skipped = st.skip.remove(id).is_some();
        let known = st.videos.iter().any(|v| v == id);
        if !known {
            st.videos.push(id.to_string());
        }
        if skipped || !known {
            st.soon = true;
            self.wake.notify_one();
        }
        true
    }

    /// Another watcher of the same channel hands over its broadcast links.
    fn adopt(&self, videos: &[String], other_from_video: bool) {
        let mut st = self.st.lock();
        for v in videos {
            if !st.videos.contains(v) {
                st.videos.push(v.clone());
            }
        }
        // The channel is also entered the ordinary way: the "you entered a video" hint is not needed.
        if !other_from_video {
            st.from_video = false;
            st.plain_video = false;
        }
        if !videos.is_empty() {
            st.soon = true;
            self.wake.notify_one();
        }
    }

    async fn run(&self) {
        self.publish(Some((State::Connecting, t!("YouTube.Status.Searching"))));
        loop {
            self.st.lock().soon = false;
            let result = self.check().await;
            let (dup, wait, soon) = {
                let mut st = self.st.lock();
                match result {
                    Ok(()) => st.error = None,
                    Err(e) => {
                        log::info!(target: "youtube", "{}: check failed: {e}", st.name);
                        st.error = Some(e);
                    }
                }
                let wait = st.error.as_ref().map_or(CHECK_EVERY, CheckError::retry_after);
                (st.dup, wait, st.soon)
            };
            if dup {
                self.yt.svc.hub.drop_status(&self.key);
                self.wait_for_the_channel().await;
                continue;
            }
            self.publish(None);
            self.st.lock().cycle += 1;
            if soon {
                // A broadcast link was added during the check: check again at once.
                self.wake.notify_one();
            }
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = self.wake.notified() => {}
                _ = self.yt.svc.route.changed() => {}
            }
        }
    }

    /// Waits until this entry may have to take over from the one that polls the same channel (it
    /// was removed from the settings).
    async fn wait_for_the_channel(&self) {
        let released = self.yt.released.notified();
        tokio::pin!(released);
        released.as_mut().enable();
        if self.other_owner().is_none() {
            return;
        }
        tokio::select! {
            _ = tokio::time::sleep(CHECK_EVERY) => {}
            _ = self.wake.notified() => {}
            _ = released => {}
        }
    }

    /// The other watcher that polls this one's channel, if there is one.
    fn other_owner(&self) -> Option<Arc<ChannelInner>> {
        let id = self.st.lock().channel_id.clone()?;
        let owner = self.yt.owners.lock().get(&id).and_then(Weak::upgrade)?;
        (!Weak::ptr_eq(&owner.me, &self.me) && !owner.cancel.is_cancelled()).then_some(owner)
    }

    async fn check(&self) -> Result<(), CheckError> {
        let yt = &self.yt;
        if self.st.lock().channel_id.is_none() {
            let (id, author) = self.resolve().await?;
            let mut st = self.st.lock();
            if let Some(author) = author {
                st.name = author;
            }
            log::info!(target: "youtube", "{} → {id}", st.name);
            st.channel_id = Some(id);
        }
        let Some(channel_id) = self.claim() else { return Ok(()) };

        let mut candidates: Vec<Candidate> = Vec::new();
        let checked_at = yt.now();
        let live_url = format!("{YT}/channel/{channel_id}/live");
        let r = yt.innertube("navigation/resolve_url", json!({ "url": live_url })).await.map_err(CheckError::Net)?;
        // Messages are new since the previous successful check (there was no broadcast then, so it
        // just started); before the first check, since the start (old messages are not dumped).
        let (since_local, cycle, polling, verified) = {
            let mut st = self.st.lock();
            let since = if st.ok_at > 0 { st.ok_at.saturating_sub(30_000) } else { st.started_at };
            st.ok_at = checked_at;
            if let Some(v) = video_id_in_endpoint(r.get("endpoint")) {
                add(&mut candidates, &v, true);
            }
            for v in &st.videos {
                add(&mut candidates, v, false);
            }
            (since, st.cycle, !st.pollers.is_empty(), st.verified)
        };

        // The Streams tab finds several broadcasts at once (a vertical one, say). It is big: while
        // a broadcast is being read, it is loaded less often.
        if cycle.is_multiple_of(if polling { 12 } else { 4 }) || !verified {
            let params = json!({ "browseId": channel_id, "params": STREAMS_TAB_PARAMS });
            match yt.innertube("browse", params).await {
                Err(e) => log::info!(target: "youtube", "streams tab unavailable: {e}"),
                Ok(b) => {
                    // A made-up UC… "resolves", but its page is the error "This channel does not exist".
                    let alerts = b.get("alerts").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
                    let error_alert = alerts
                        .iter()
                        .any(|a| at(a, &["alertRenderer", "type"]).and_then(Value::as_str) == Some("ERROR"));
                    if !truthy(b.get("contents")) && error_alert {
                        return Err(CheckError::ChannelNotFound);
                    }
                    for v in live_in_browse(&b) {
                        add(&mut candidates, &v, true);
                    }
                    let title = truthy_text(at(&b, &["metadata", "channelMetadataRenderer", "title"]))
                        .or_else(|| truthy_text(at(&b, &["header", "pageHeaderRenderer", "pageTitle"])));
                    let mut st = self.st.lock();
                    st.verified = true;
                    if let Some(title) = title {
                        st.name = title;
                    }
                }
            }
        }

        self.check_pollers(cycle).await;
        self.open_new(candidates, since_local).await
    }

    /// Finds the channel id of what was entered.
    async fn resolve(&self) -> Result<(String, Option<String>), CheckError> {
        let yt = &self.yt;
        if let Some(video) = &self.entry.video_id {
            let info = yt.video_info(video).await.map_err(CheckError::Net)?;
            let id = info.channel_id.ok_or(match info.refusal {
                Some(reason) => CheckError::Refused(reason),
                None => CheckError::VideoNotFound,
            })?;
            return Ok((id, Some(info.author).filter(|a| !a.is_empty())));
        }
        let url = self.entry.url.clone().unwrap_or_default();
        // YouTube answers 404 for a handle that does not exist: that is not "no connection".
        let r = match yt.innertube("navigation/resolve_url", json!({ "url": url })).await {
            Ok(r) => r,
            Err(Problem::Status(404)) => return Err(CheckError::ChannelNotFound),
            Err(e) => return Err(CheckError::Net(e)),
        };
        let id = at(&r, &["endpoint", "browseEndpoint", "browseId"]).and_then(Value::as_str);
        match id.filter(|id| is_channel_id(id)) {
            Some(id) => Ok((id.to_string(), None)),
            None => Err(CheckError::ChannelNotFound),
        }
    }

    /// Broadcasts being read: did a scheduled one start, did one end? (YouTube keeps serving the
    /// chat of an ended broadcast for minutes; the dock should not say "connected" meanwhile.)
    /// Once a minute; "not live" is confirmed 20 seconds later before the chat is closed.
    async fn check_pollers(&self, cycle: u64) {
        let pollers = self.st.lock().pollers.clone();
        for (id, p) in pollers {
            if p.not_live() == 0 && !cycle.is_multiple_of(3) {
                continue;
            }
            let Ok(info) = self.yt.video_info(&id).await else { continue };
            if info.channel_id.is_none() {
                continue;
            }
            if info.live || info.upcoming {
                p.set_not_live(0);
                p.confirm();
            }
            let name = self.st.lock().name.clone();
            if info.live && p.upcoming() {
                log::info!(target: "youtube", "{name}: broadcast {id} started");
                p.set_upcoming(false);
            } else if !info.live && !info.upcoming {
                let n = p.not_live() + 1;
                p.set_not_live(n);
                if n >= 2 {
                    log::info!(target: "youtube", "{name}: broadcast {id} ended");
                    p.finish();
                }
            }
        }
    }

    /// Starts reading the candidates that are live or scheduled.
    async fn open_new(&self, candidates: Vec<Candidate>, since_local: u64) -> Result<(), CheckError> {
        let yt = &self.yt;
        let now = yt.now();
        self.st.lock().elsewhere = false;
        for Candidate { id, named_live } in candidates {
            {
                let mut st = self.st.lock();
                if st.pollers.len() >= MAX_STREAMS {
                    break;
                }
                let ours = st.pollers.iter().any(|(v, _)| *v == id);
                if !ours && yt.is_reading(&id) {
                    st.elsewhere = true;
                    continue;
                }
                if ours || st.skip.get(&id).is_some_and(|until| *until > now) {
                    continue;
                }
            }
            let info = yt.video_info(&id).await.map_err(CheckError::Net)?;
            let mut st = self.st.lock();
            if self.cancel.is_cancelled() {
                return Ok(());
            }
            if !info.author.is_empty() {
                st.name = info.author.clone();
            }
            let unconfirmed = info.channel_id.is_none();
            if unconfirmed {
                // Nothing is known about the video. One its channel names as live is read anyway:
                // the chat page often works where the player refuses.
                st.refused = info.refusal.map(|reason| (reason, now + REFUSED_SHOWN_MS));
                if !named_live {
                    st.skip.insert(id, now + DOUBTFUL_SKIP_MS);
                    continue;
                }
            } else if !info.live && !info.upcoming {
                st.refused = None;
                // An entered link that is not a live broadcast: not checked again, the channel is watched.
                let before = st.videos.len();
                st.videos.retain(|v| *v != id);
                if st.videos.len() != before && !info.stream && st.from_video {
                    st.plain_video = true;
                }
                st.skip.insert(id, now + if named_live { DOUBTFUL_SKIP_MS } else { NOT_LIVE_SKIP_MS });
                continue;
            } else {
                st.refused = None;
            }
            let kind = match (unconfirmed, info.upcoming) {
                (true, _) => "unconfirmed broadcast",
                (false, true) => "scheduled broadcast",
                (false, false) => "broadcast",
            };
            log::info!(target: "youtube", "{}: found {kind} {id} “{}”", st.name, info.title);
            st.plain_video = false;
            let setup = ChatSetup {
                title: info.title,
                upcoming: info.upcoming,
                since: yt.to_yt(since_local),
                unconfirmed,
                channel_label: st.name.clone(),
                source: st.channel_id.as_deref().map(channel_source).unwrap_or_default(),
                on_change: {
                    let me = self.me.clone();
                    Box::new(move || {
                        if let Some(me) = me.upgrade() {
                            me.publish(None);
                        }
                    })
                },
                on_end: {
                    let (me, id) = (self.me.clone(), id.clone());
                    Box::new(move |reason| {
                        if let Some(me) = me.upgrade() {
                            me.chat_ended(&id, reason);
                        }
                    })
                },
            };
            let poller = ChatReader::new(yt.clone(), &id, setup);
            st.pollers.push((id, poller.clone()));
            drop(st);
            poller.start();
        }
        Ok(())
    }

    /// A chat closed by itself. The player is asked about the broadcast again in a minute: when it
    /// is over, that is the last question; when the chat was closed by mistake, it is read on.
    fn chat_ended(&self, id: &str, reason: EndReason) {
        let now = self.yt.now();
        {
            let mut st = self.st.lock();
            st.pollers.retain(|(v, _)| v != id);
            st.skip.insert(id.to_string(), now + DOUBTFUL_SKIP_MS);
        }
        log::info!(target: "youtube", "{id}: chat closed ({reason:?})");
        self.publish(None);
        // Without a chat nothing was read and nothing changed: the next regular check will do.
        if reason != EndReason::NoChat {
            self.refresh();
        }
    }

    /// Becomes the watcher of its channel, or hands its broadcast links to the one that already is.
    /// Returns the channel id when this watcher should go on.
    fn claim(&self) -> Option<String> {
        if self.cancel.is_cancelled() {
            return None;
        }
        let id = self.st.lock().channel_id.clone()?;
        self.yt.learn_channel(&self.key, &id);
        let mut owners = self.yt.owners.lock();
        let owner = owners.get(&id).and_then(Weak::upgrade);
        if let Some(owner) = owner.filter(|o| !Weak::ptr_eq(&o.me, &self.me) && !o.cancel.is_cancelled()) {
            // Handed over once: later the owner knows more about them (that one ended, say).
            let handed = {
                let mut st = self.st.lock();
                st.dup = true;
                let first = !Weak::ptr_eq(&st.handed_to, &owner.me);
                st.handed_to = owner.me.clone();
                first.then(|| (st.videos.clone(), st.from_video))
            };
            if let Some((videos, from_video)) = handed {
                log::info!(target: "youtube", "{}: this channel is also entered in another form, checking it once", self.key);
                owner.adopt(&videos, from_video);
            }
            return None;
        }
        owners.insert(id.clone(), self.me.clone());
        let mut st = self.st.lock();
        if st.dup {
            log::info!(target: "youtube", "{}: the other entry of this channel is gone, taking over", self.key);
            st.dup = false;
            st.handed_to = Weak::new();
            st.cycle = 0;
        }
        Some(id)
    }

    /// Publishes the channel status, or `forced` state and text.
    fn publish(&self, forced: Option<(State, String)>) {
        let st = self.st.lock();
        if st.dup || self.cancel.is_cancelled() {
            return;
        }
        let refusal = st.refused.as_ref().filter(|(_, until)| *until > self.yt.now()).map(|(reason, _)| reason);
        // A chat tried in spite of a refusal is worth a row once it answers.
        let tried = |p: &ChatReader| refusal.is_some() && p.unconfirmed() && p.info().state == State::Connecting;
        let streams: Vec<_> = st.pollers.iter().filter(|(_, p)| !tried(p)).map(|(_, p)| p.info()).collect();
        let route = self.yt.route_kind();
        let (state, line) = if let Some((state, text)) = forced {
            (state, Line { text, detail: None })
        } else if streams.iter().any(|s| s.state == State::Ok) {
            let text = if streams.len() > 1 {
                t!("YouTube.Status.ConnectedMany", n = streams.len())
            } else {
                t!("YouTube.Status.ConnectedOne")
            };
            (State::Ok, Line { text, detail: None })
        } else if !streams.is_empty() {
            // A broadcast was found but its chat does not load: usually the connection dropped.
            let off = st.pollers.iter().find_map(|(_, p)| p.chat_off().map(|text| (text, p.upcoming())));
            let down = st.pollers.iter().find_map(|(_, p)| p.net_error());
            match (off, down) {
                (Some((text, true)), _) => (
                    State::Wait,
                    Line {
                        text: t!("YouTube.Status.ChatOpensLater"),
                        detail: Some(t!("YouTube.Status.YouTubeSays", text = text)),
                    },
                ),
                (Some((text, false)), _) => (State::Error, chat_off(&text)),
                (None, Some(problem)) => (State::Error, net_problem(&problem, route, true)),
                (None, None) => (State::Connecting, Line { text: t!("YouTube.Status.ConnectingChat"), detail: None }),
            }
        } else if let Some(error) = &st.error {
            (State::Error, error.line(&self.yt))
        } else if st.elsewhere {
            let line =
                Line { text: t!("YouTube.Status.ReadViaLink"), detail: Some(t!("YouTube.Status.ReadViaLinkHint")) };
            (State::Ok, line)
        } else if let Some(reason) = refusal {
            (State::Error, refused(reason))
        } else if st.plain_video && st.from_video {
            let line =
                Line { text: t!("YouTube.Status.PlainVideo"), detail: Some(t!("YouTube.Status.PlainVideoHint")) };
            (State::Wait, line)
        } else {
            (State::Wait, Line { text: t!("YouTube.Status.Waiting"), detail: None })
        };
        let mut status =
            Status::new("youtube", st.name.clone(), state, line.text).detail(line.detail.unwrap_or_default());
        status.streams = Some(streams);
        // Published under the lock, so two publishes never overtake each other.
        self.yt.svc.hub.set_status(&self.key, status);
    }
}

/// The video a `navigation/resolve_url` endpoint points to.
fn video_id_in_endpoint(ep: Option<&Value>) -> Option<String> {
    let ep = ep?;
    if let Some(id) = truthy_text(at(ep, &["watchEndpoint", "videoId"])) {
        return Some(id);
    }
    let url = truthy_text(at(ep, &["commandMetadata", "webCommandMetadata", "url"]))?;
    url.match_indices("v=").find_map(|(i, _)| {
        let before = url[..i].chars().next_back();
        let id = url.get(i + 2..i + 13)?;
        (matches!(before, Some('?' | '&')) && is_video_id(id)).then(|| id.to_string())
    })
}

/// Video ids of the broadcasts marked live in a channel's Streams tab.
fn live_in_browse(data: &Value) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Array(list) => list.iter().for_each(|x| walk(x, out)),
            Value::Object(o) => {
                if let Some(lv) = o.get("lockupViewModel")
                    && let Some(id) = truthy_text(lv.get("contentId")).filter(|id| is_video_id(id))
                {
                    if lv.to_string().contains("THUMBNAIL_OVERLAY_BADGE_STYLE_LIVE\"") && !out.contains(&id) {
                        out.push(id);
                    }
                    return;
                }
                let vr = o.get("videoRenderer").filter(|v| truthy(Some(v))).or_else(|| o.get("gridVideoRenderer"));
                if let Some(vr) = vr
                    && let Some(id) = truthy_text(vr.get("videoId"))
                {
                    let s = vr.to_string();
                    if (s.contains("\"style\":\"LIVE\"") || s.contains("BADGE_STYLE_TYPE_LIVE_NOW"))
                        && !out.contains(&id)
                    {
                        out.push(id);
                    }
                    return;
                }
                o.values().for_each(|x| walk(x, out));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(data, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{Kit, Reply};

    #[tokio::test(start_paused = true)]
    async fn nothing_is_published_or_started_after_stop() {
        // The watcher's task may still be between two awaits on another thread when `stop` runs.
        let kit = Kit::new();
        let yt = YouTube::new(kit.svc.clone());
        let entry = ChannelEntry { channel_id: Some("UCfixture0001xxxxxxxxxxx".into()), ..Default::default() };
        let w = yt.channel(entry);
        w.inner.publish(None);
        assert!(kit.svc.hub.status(&w.inner.key).is_some());
        w.inner.stop();
        assert!(kit.svc.hub.status(&w.inner.key).is_none());
        w.inner.publish(None);
        w.inner.publish(Some((State::Connecting, "…".into())));
        assert!(kit.svc.hub.status(&w.inner.key).is_none(), "no status reappears after stop");
        kit.http.on("youtubei/v1/player", None, vec![Reply::json(&json!({ "videoDetails": { "isLive": true } }))]);
        w.inner.open_new(vec![Candidate { id: "LIVEVIDEO01".into(), named_live: true }], 0).await.ok();
        assert!(w.inner.st.lock().pollers.is_empty(), "no reader starts after stop");
        assert!(!yt.is_reading("LIVEVIDEO01"));
    }

    #[test]
    fn video_ids_in_endpoints() {
        let ep = json!({ "watchEndpoint": { "videoId": "dQw4w9WgXcQ" } });
        assert_eq!(video_id_in_endpoint(Some(&ep)).as_deref(), Some("dQw4w9WgXcQ"));
        let ep = json!({ "commandMetadata": { "webCommandMetadata": { "url": "/watch?xv=bad&v=dQw4w9WgXcQ&t=1" } } });
        assert_eq!(video_id_in_endpoint(Some(&ep)).as_deref(), Some("dQw4w9WgXcQ"));
        let ep = json!({ "browseEndpoint": { "browseId": "UC" } });
        assert_eq!(video_id_in_endpoint(Some(&ep)), None);
    }

    #[test]
    fn live_broadcasts_in_the_streams_tab() {
        let data = json!({ "contents": [
            { "lockupViewModel": { "contentId": "AAAAAAAAAAA", "x": { "badgeStyle": "THUMBNAIL_OVERLAY_BADGE_STYLE_LIVE" } } },
            { "lockupViewModel": { "contentId": "BBBBBBBBBBB", "x": { "badgeStyle": "THUMBNAIL_OVERLAY_BADGE_STYLE_DEFAULT" } } },
            { "gridVideoRenderer": { "videoId": "CCCCCCCCCCC", "badges": [{ "style": "BADGE_STYLE_TYPE_LIVE_NOW" }] } },
            { "deep": { "videoRenderer": { "videoId": "DDDDDDDDDDD", "overlay": { "style": "LIVE" } } } },
            { "videoRenderer": { "videoId": "EEEEEEEEEEE", "overlay": { "style": "DEFAULT" } } },
        ] });
        assert_eq!(live_in_browse(&data), ["AAAAAAAAAAA", "CCCCCCCCCCC", "DDDDDDDDDDD"]);
    }
}
